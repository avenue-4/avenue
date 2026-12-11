//! cSLString, fn:LoadExemplarString, fn:LoadString: port of the original game module (sheet R1-O0-11).

use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::{EngineString, PersistResourceKey, PropertyHolderInterface, StringDetokenizerInterface};

/// Type of the LTEXT resources. The constructor from ids stores the key type `0x2026960b00000000` (refcount 0, key type), and the loader builds the same key.
pub const LTEXT_TYPE: u32 = 0x2026_960b;

/// A `EngineString` paired with the key of its LTEXT resource.
pub struct SLString {
    /// The text and its reference count make up the base `EngineString`.
    pub string: EngineString,
    /// Identifies the LTEXT resource.
    pub key: PersistResourceKey,
}

impl Default for SLString {
    fn default() -> Self {
        Self::new()
    }
}

impl SLString {
    /// Empty string with a zero key.
    pub fn new() -> Self {
        Self { string: EngineString::new(), key: PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 } }
    }

    /// Builds the string from a key, then loads it with `convert_tokens`. The load result is ignored.
    pub fn from_key(key: &PersistResourceKey, convert_tokens: bool) -> Self {
        let mut s = Self { string: EngineString::new(), key: *key };
        s.load(convert_tokens, false);
        s
    }

    /// Builds the string from the key (LTEXT type, group, instance), then loads it with `convert_tokens`.
    pub fn from_ids(group: u32, instance: u32, convert_tokens: bool) -> Self {
        let key = PersistResourceKey { type_id: LTEXT_TYPE, group_id: group, instance_id: instance };
        let mut s = Self { string: EngineString::new(), key };
        s.load(convert_tokens, false);
        s
    }

    /// Loads the text for this key from the resource manager, asking for it as a string. The group is combined with the current language. If the language is non-zero and that lookup fails, it retries with the plain group.
    /// When found, the text is copied in. If `convert_tokens` is set, tokens are converted with a null detokenizer and `html_clean`. Every bullet U+2022 (bytes e2 80 a2) is then replaced in place by a zero-width space U+200B (bytes e2 80 8b), and the function returns true. Otherwise (no resource manager, or not found) the string is cleared and the function returns false.
    /// The resource manager is `dyn Any` in av_iface, and its interface lives above this crate. So the language and the LTEXT fetch come from the [`SLStringEnv`] the app installs with `ctx().set_sl_string_env`.
    pub fn load(&mut self, convert_tokens: bool, html_clean: bool) -> bool {
        // Unlike the original game, with no SLStringEnv installed the LTEXT fetch (GetResource) cannot
        // be made, so it takes the "not found" path (string resized to 0, false).
        // The app installs the env at startup.
        if let (Some(rm), Some(env)) = (ctx().try_rm(), ctx().try_sl_string_env()) {
            let lang = env.current_language();
            let mut key = self.key;
            key.group_id = self.key.group_id.wrapping_add(lang);
            let mut text = env.get_ltext(&rm, &key);
            if lang != 0 && text.is_none() {
                key.group_id = self.key.group_id;
                text = env.get_ltext(&rm, &key);
            }
            if let Some(text) = text {
                self.string = EngineString::from_str(&text);
                if convert_tokens {
                    self.convert_tokens(None, html_clean);
                }
                // Find(bullet, pos, true) / Replace(pos, zero-width space): same byte length, so
                // the in-place loop is a plain replace.
                const BULLET: &str = "\u{2022}";
                if self.string.as_str().contains(BULLET) {
                    let replaced = self.string.as_str().replace(BULLET, "\u{200b}");
                    self.string = EngineString::from_str(&replaced);
                }
                return true;
            }
        }
        self.string.resize(0);
        false
    }

    /// Copies the text and the key from another string. Self-assignment cannot happen under the borrow rules, so no check is needed.
    pub fn assign(&mut self, other: &SLString) {
        self.string.copy_from(&other.string);
        self.key = other.key;
    }

    /// Assigns the text from a plain string. The key is kept.
    pub fn assign_gz(&mut self, s: &EngineString) {
        self.string.copy_from(s);
    }

    /// Writes the key into the given out-parameter.
    pub fn get_key(&self, key: &mut PersistResourceKey) {
        *key = self.key;
    }

    /// Replaces the key.
    pub fn set_key(&mut self, key: &PersistResourceKey) {
        self.key = *key;
    }

    /// Detokenizes the text with the given detokenizer, or the global default if none is given. If neither is available, nothing happens. The HTML-clean mode is set for the call and restored afterwards. Always returns false.
    /// The text is detokenized from a copy rather than in place. The result is the same.
    pub fn convert_tokens(
        &mut self,
        detokenizer: Option<&Rc<dyn StringDetokenizerInterface>>,
        html_clean: bool,
    ) -> bool {
        let global;
        let d = if let Some(d) = detokenizer {
            d
        } else {
            global = ctx().try_string_detokenizer();
            match global.as_ref() {
                Some(d) => d,
                None => return false,
            }
        };
        let old = d.get_html_clean_mode();
        d.set_html_clean_mode(html_clean);
        let source = EngineString::from_str(self.string.as_str());
        d.detokenize(&source, &mut self.string);
        d.set_html_clean_mode(old);
        false
    }
}

pub use av_iface::SLStringEnv;

impl Drop for SLString {
    /// The owned string is freed by Rust when the value is dropped.
    fn drop(&mut self) {}
}

/// Free-function loader for an LTEXT resource, given group and instance. It looks up the resource in the current language, and retries with the plain group if the language is non-zero and the lookup fails. The language and the fetch come from the [`SLStringEnv`], as in [`SLString::load`].
/// When found, the text is copied into `s` and detokenized with the given detokenizer, or the global default. The detokenizer's result decides success. With no detokenizer at all, it counts as success. The resource is then released.
/// On success every bullet U+2022 is replaced in place by a zero-width space U+200B, and the function returns true. Otherwise (no resource manager, not found, or detokenize failed) `s` is cleared and the function returns false.
/// The text is detokenized from a copy rather than in place. The result is the same.
pub fn load_string(
    s: &mut EngineString,
    group: u32,
    instance: u32,
    detokenizer: Option<&Rc<dyn StringDetokenizerInterface>>,
) -> bool {
    // Unlike the original game, with no SLStringEnv installed the LTEXT fetch (GetResource)
    // cannot be made, so it takes the "not found" path (Resize(0), false).
    // The app installs the env at startup.
    if let (Some(rm), Some(env)) = (ctx().try_rm(), ctx().try_sl_string_env()) {
        let lang = env.current_language();
        let mut key =
            PersistResourceKey { type_id: LTEXT_TYPE, group_id: lang.wrapping_add(group), instance_id: instance };
        let mut text = env.get_ltext(&rm, &key);
        if lang != 0 && text.is_none() {
            key.group_id = group;
            text = env.get_ltext(&rm, &key);
        }
        let ok = match text {
            None => false,
            Some(text) => {
                s.strncpy(&text, text.len());
                let global;
                let d = if let Some(d) = detokenizer {
                    Some(d)
                } else {
                    global = ctx().try_string_detokenizer();
                    global.as_ref()
                };
                match d {
                    None => true,
                    Some(d) => {
                        let source = EngineString::from_str(s.as_str());
                        d.detokenize(&source, s)
                    }
                }
            }
        };
        if ok {
            // Find(bullet, pos, true) / Replace(pos, zero-width space): same byte length and the
            // bullet cannot overlap itself, so the in-place loop is a plain replace.
            const BULLET: &str = "\u{2022}";
            if s.as_str().contains(BULLET) {
                let replaced = s.as_str().replace(BULLET, "\u{200b}");
                s.strncpy(&replaced, replaced.len());
            }
            return true;
        }
    }
    s.resize(0);
    false
}

/// Resource type of exemplars.
pub const EXEMPLAR_TYPE: u32 = 0x6534_284a;
/// Interface requested when fetching exemplar resources.
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// Reads a string named by a property on a property holder. The property's key is looked up first, with the key zeroed beforehand. If the property is missing, returns false and leaves `s` untouched. Otherwise loads the string using the group and instance from that key.
/// The holder is not null-checked, so a missing holder panics.
pub fn load_exemplar_string_from_holder(
    s: &mut EngineString,
    holder: Option<&Rc<dyn PropertyHolderInterface>>,
    property: u32,
    detokenizer: Option<&Rc<dyn StringDetokenizerInterface>>,
) -> bool {
    let holder = holder.expect("NULL cISCPropertyHolder (the original crashes)");
    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    if !crate::property::PropertyHelp::get_property_value_key(&**holder, property, &mut key) {
        return false;
    }
    load_string(s, key.group_id, key.instance_id, detokenizer)
}

/// Fetches an exemplar by type, group and instance as a private copy, not the cached one. It then reads the string from the exemplar's property holder using the given property and detokenizer. Returns false if the exemplar is not found.
/// The exemplar is released when its handle is dropped. The resource manager is not null-checked, so a missing one panics.
pub fn load_exemplar_string(
    s: &mut EngineString,
    group: u32,
    instance: u32,
    property: u32,
    detokenizer: Option<&Rc<dyn StringDetokenizerInterface>>,
) -> bool {
    let key = PersistResourceKey { type_id: EXEMPLAR_TYPE, group_id: group, instance_id: instance };
    let rm = ctx().rm();
    let mut out = None;
    if !rm.get_private_resource(&key, IID_ISC_RES_EXEMPLAR, &mut out, 0, None) {
        return false;
    }
    let Some(any) = out else { return false };
    let ex: Rc<dyn av_iface::ResExemplarInterface> =
        any.role::<dyn av_iface::ResExemplarInterface>().expect("GetPrivateResource(0xa52160f5): cISCResExemplar");
    let holder = ex.as_isc_property_holder();
    let r = load_exemplar_string_from_holder(s, holder.as_ref(), property, detokenizer);
    drop(holder);
    drop(ex);
    r
}

#[cfg(test)]
mod load_string_tests;
