use std::collections::BTreeMap;

use crate::cast::*;
use crate::string::EngineString;

/// The separator between a category and the rest of a registry name: `://`, three bytes.
pub const CATEGORY_SEPARATOR: &str = "://";
/// `sTokenSeparator` (same initializer: short-string word 0x2f02 = length 1, "/").
pub const TOKEN_SEPARATOR: &str = "/";

/// `std::string(s.c_str())`: the original copies key and value through `strlen`,
/// so an embedded NUL ends them.
fn until_nul(s: &str) -> &str {
    match s.find('\0') {
        Some(i) => &s[..i],
        None => s,
    }
}

/// The position is held in a 32-bit unsigned value, so a not-found result is 0xffffffff rather than `usize::MAX`.
fn find_u32(s: &str, pat: &str) -> u32 {
    match s.find(pat) {
        Some(i) => i.trunc::<u32>(),
        None => u32::MAX,
    }
}

/// Slicing from `pos` panics when `pos` is past the end of the string. Nothing catches this, so the process ends.
fn substr_from(s: &str, pos: u64) -> &str {
    assert!(
        pos <= s.len() as u64,
        "std::out_of_range: basic_string (cGZRegistry::Register, pos {pos} > size {})",
        s.len()
    );
    &s[pos.wrap::<usize>()..]
}

/// `std::string(str, 0, n)` with `n` the 32-bit position (0xffffffff = all).
fn substr_to(s: &str, n: u32) -> &str {
    &s[..(n as usize).min(s.len())]
}

/// Key-value registry for game configuration and properties.
/// Supports nested keys separated by '.' and stores variants (int, float, string, etc.).
pub struct Registry {
    /// Port-side value store (`keys()` and Debug walk it). A `BTreeMap`, not a `HashMap`: std's `RandomState` would
    /// give those walks a different order every run (B0272).
    entries: BTreeMap<String, RegistryValue>,
    /// Maps each category to its (key, value) pairs.
    /// Categories are ordered by byte comparison, matching `String` ordering. New entries are pushed after existing ones in the same category.
    map: BTreeMap<String, Vec<(String, String)>>,
}

#[derive(Clone, Debug)]
pub enum RegistryValue {
    Int(i32),
    UInt(u32),
    Float(f32),
    Double(f64),
    String(String),
    Bool(bool),
    SubRegistry(Registry),
}

impl Registry {
    pub fn new() -> Self {
        Self { entries: BTreeMap::new(), map: BTreeMap::new() }
    }

    /// Parses a name of the form `category://key/value`.
    /// The category is everything before the first `://`, or the whole name if there is no separator. The key is the text after the separator up to the first `/`, and the value is what follows up to the next `/`.
    /// Key and value are cut at the first NUL byte; the category is not.
    /// The entry is added after existing entries with the same category.
    /// Always returns true. A name without `://`, or with no `/` after the separator, panics.
    pub fn register(&mut self, name: &str) -> bool {
        // l608.f178 = std::string(GetData(), Strlen()).
        let s = name;
        let cat_end = find_u32(s, CATEGORY_SEPARATOR);
        // f60.append(substr(0, pos)).
        let category = substr_to(s, cat_end).to_string();
        let s = substr_from(s, u64::from(cat_end) + CATEGORY_SEPARATOR.len() as u64);
        let key_end = find_u32(s, TOKEN_SEPARATOR);
        // key (fb0) = EngineString(substr(0, pos).c_str()).
        let key = until_nul(substr_to(s, key_end)).to_string();
        let s = substr_from(s, u64::from(key_end) + TOKEN_SEPARATOR.len() as u64);
        let value_end = find_u32(s, TOKEN_SEPARATOR);
        // value (f88) = EngineString(substr(0, pos).c_str()).
        let value = until_nul(substr_to(s, value_end)).to_string();
        self.map.entry(category).or_default().push((key, value));
        true
    }

    /// Builds `category://key/value` into `out`. Returns false and leaves `out` untouched when the category is `None`.
    /// Each part is cut at its first NUL byte.
    pub fn make_registry_name(&self, category: Option<&str>, key: &str, value: &str, out: &mut EngineString) -> bool {
        let Some(category) = category else { return false };
        let mut l80 = String::new();
        l80.push_str(until_nul(category));
        l80.push_str(CATEGORY_SEPARATOR);
        l80.push_str(until_nul(key));
        l80.push_str(TOKEN_SEPARATOR);
        l80.push_str(until_nul(value));
        *out = EngineString::from_str(until_nul(&l80));
        true
    }

    /// Returns false if the callback or `data` is null. The category is not null-checked.
    /// Otherwise, starting at the first entry for the category and continuing to the end, calls the callback with (key, value, data) for each entry whose category matches exactly (case-sensitive). Matching entries are contiguous, so only they are visited.
    /// Returns true whether or not any entries were found.
    pub fn enum_category(
        &self,
        category: &str,
        cb: Option<fn(&EngineString, &EngineString, *mut std::ffi::c_void)>,
        user_data: *mut std::ffi::c_void,
    ) -> bool {
        let Some(cb) = cb else { return false };
        if user_data.is_null() {
            return false;
        }
        if let Some(list) = self.map.get(until_nul(category)) {
            for (k, v) in list {
                cb(&EngineString::from_str(k), &EngineString::from_str(v), user_data);
            }
        }
        true
    }

    pub fn set_int(&mut self, key: &str, value: i32) {
        self.entries.insert(key.to_string(), RegistryValue::Int(value));
    }

    pub fn get_int(&self, key: &str) -> Option<i32> {
        match self.entries.get(key) {
            Some(RegistryValue::Int(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn set_uint(&mut self, key: &str, value: u32) {
        self.entries.insert(key.to_string(), RegistryValue::UInt(value));
    }

    pub fn get_uint(&self, key: &str) -> Option<u32> {
        match self.entries.get(key) {
            Some(RegistryValue::UInt(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn set_float(&mut self, key: &str, value: f32) {
        self.entries.insert(key.to_string(), RegistryValue::Float(value));
    }

    pub fn get_float(&self, key: &str) -> Option<f32> {
        match self.entries.get(key) {
            Some(RegistryValue::Float(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn set_string(&mut self, key: &str, value: &str) {
        self.entries.insert(key.to_string(), RegistryValue::String(value.to_string()));
    }

    pub fn get_string(&self, key: &str) -> Option<&str> {
        match self.entries.get(key) {
            Some(RegistryValue::String(v)) => Some(v),
            _ => None,
        }
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.entries.insert(key.to_string(), RegistryValue::Bool(value));
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.entries.get(key) {
            Some(RegistryValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn remove(&mut self, key: &str) -> bool {
        self.entries.remove(key).is_some()
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(std::string::String::as_str)
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for Registry {
    fn clone(&self) -> Self {
        Self { entries: self.entries.clone(), map: self.map.clone() }
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.entries.iter()).finish()
    }
}

#[cfg(test)]
mod tests;
