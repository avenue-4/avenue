//! `FeatureManager`: a COM-style manager whose feature set and installed-expansion mask are statics shared by every instance.
//! Static initialisation registers `static_shutdown` as a shutdown callback with the app. It then checks resource instances `0x2b563701 + i` for i in 0..32 in type 0, group `0x8a5971c5`. Each instance found sets bit i of the installed-expansion mask and runs the `Features` section of that resource through `enable_features`, read as an INI file.
//! `enable_features`: the id is `rz_convert_to_uint_ptr_a(key)`. A value that lowercases to "off" erases the id; any other value inserts it.
//! Port notes:
//! - Resource bytes are fetched with `sl::rm()?.get_resource_data(&key)` rather than by opening a database record.
//! - Registering the shutdown callback with the app is not yet implemented (`app/core.rs` still has a `todo!`), so the registration is kept here ([`take_pending_shutdown_callback`]) and handed to the app during init.
//! - The INI loader only reads from a file path, so the record's INI text is parsed here with the same rules: lines, case-insensitive `[section]` headers, trimmed `key=value` pairs, `;`/`#` comments, and entries kept in file order.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::FeatureManagerInterface;
use framework::Object;

use crate::thread_state::THREAD_STATE;
use av_iface::iface::ResourceKey;
use framework::cast::*;

pub const IID_FEATUREMANAGER: u32 = 0x0b562673;
/// Group of the expansion-pack feature records (`StaticInit`).
pub const FEATURE_GROUP: u32 = 0x8a5971c5;
/// Instance of pack 1's record; pack n+1 is this + n.
pub const FEATURE_INSTANCE_BASE: u32 = 0x2b563701;

thread_local! {
    /// Whether static initialisation has already run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Dropping the manager does no work beyond the default field drop.
pub struct FeatureManager {
    pub ref_count: framework::refcount::RefCount,
    /// Whether initialization has finished (see Init :198 and Shutdown :207).
    pub initialized: Cell<bool>,
}

/// Parses a numeric string like `strtoul`: base 16 if it starts with `0x`/`0X` or a hex letter appears before the first non-digit, otherwise base 10.
pub fn convert_to_uint_ptr_a(s: &str) -> u64 {
    let b = s.as_bytes();
    let base = if b.len() >= 2 && b[0] == b'0' && (b[1] | 0x20) == b'x' {
        16
    } else {
        let mut base = 10;
        for &c in b {
            if c.is_ascii_hexdigit() && !c.is_ascii_digit() {
                base = 16;
                break;
            }
            if !c.is_ascii_digit() {
                break;
            }
        }
        base
    };
    strtoul(b, base)
}

/// strtoul(s, 0, base) for base 10/16 (leading space, sign, 0x prefix for
/// 16, `ULONG_MAX` on overflow, negation of the magnitude for '-').
fn strtoul(b: &[u8], base: u32) -> u64 {
    let mut i = 0;
    while i < b.len() && (b[i] == b' ' || (9..=13).contains(&b[i])) {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if base == 16
        && b.get(i) == Some(&b'0')
        && b.get(i + 1).is_some_and(|c| c | 0x20 == b'x')
        && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        i += 2;
    }
    let mut v: u64 = 0;
    let mut over = false;
    while let Some(d) = b.get(i).and_then(|&c| (c as char).to_digit(base)) {
        match v.checked_mul(u64::from(base)).and_then(|x| x.checked_add(u64::from(d))) {
            Some(x) => v = x,
            None => over = true,
        }
        i += 1;
    }
    if over {
        return u64::MAX;
    }
    if neg { v.wrapping_neg() } else { v }
}

/// Returns the (key, value) pairs of `section` in the INI text, in file order.
fn ini_section_entries(text: &str, section: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if let Some(end) = line.find(']') {
                cur = line[1..end].to_lowercase();
            }
        } else if let Some(eq) = line.find('=') {
            let k = line[..eq].trim();
            if !k.is_empty() && cur == section.to_lowercase() {
                out.push((k.to_string(), line[eq + 1..].trim().to_string()));
            }
        }
    }
    out
}

/// Applies one `Features` entry: the key is parsed as a feature id. A value equal to `off` (case-insensitive) removes the id; any other value adds it.
fn enable_features(key: &str, value: &str) {
    let id = convert_to_uint_ptr_a(key).trunc::<u32>();
    let v = value.to_lowercase();
    THREAD_STATE.with(|tls| {
        let s = &tls.feature_set;
        let mut s = s.borrow_mut();
        if v == "off" {
            s.remove(&id);
        } else {
            s.insert(id);
        }
    });
}

impl FeatureManager {
    /// Creates a manager with its init flag and reference count starting at zero.
    pub fn new() -> Rc<FeatureManager> {
        Rc::new(FeatureManager { ref_count: framework::refcount::RefCount::new(0), initialized: Cell::new(false) })
    }
    /// Called by the app during startup, after its first init hook has run.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        Self::static_init();
        true
    }
    /// Clears the init flag only; the statics are torn down by `static_shutdown`.
    pub fn shutdown(&self) -> bool {
        self.initialized.set(false);
        true
    }
    /// `StaticInit` (:62).
    pub fn static_init() -> bool {
        if STATIC_INITIALIZED.get() {
            return true;
        }
        STATIC_INITIALIZED.set(true);
        THREAD_STATE.with(|tls| tls.pending_shutdown.set(true));
        THREAD_STATE.with(|tls| tls.eps_installed.set(0));
        THREAD_STATE.with(|tls| tls.feature_set.borrow_mut().clear());
        let rm = crate::app_statics::rm();
        for i in 0..32u32 {
            let key = ResourceKey { type_id: 0, group_id: FEATURE_GROUP, instance_id: FEATURE_INSTANCE_BASE + i };
            // GetResourceAsFile: false without spRM.
            let Some(data) = rm.as_ref().and_then(|rm| rm.get_resource_data(&key)) else { continue };
            THREAD_STATE.with(|tls| tls.eps_installed.set(THREAD_STATE.with(|tls| tls.eps_installed.get()) | 1 << i));
            let text = String::from_utf8_lossy(&data);
            for (k, v) in ini_section_entries(&text, "Features") {
                enable_features(&k, &v);
            }
        }
        true
    }
    pub fn static_shutdown() -> bool {
        if !STATIC_INITIALIZED.get() {
            return true;
        }
        STATIC_INITIALIZED.set(false);
        THREAD_STATE.with(|tls| tls.eps_installed.set(0));
        THREAD_STATE.with(|tls| tls.feature_set.borrow_mut().clear());
        true
    }
    pub fn is_feature_enabled(&self, feature: u32) -> bool {
        THREAD_STATE.with(|tls| tls.feature_set.borrow().contains(&feature))
    }
    /// Pack n is reported by bit n-1. Shift counts wrap modulo 32.
    pub fn is_expansion_pack_installed(&self, pack: u32) -> bool {
        (THREAD_STATE.with(|tls| tls.eps_installed.get()) >> (pack.wrapping_sub(1) & 31)) & 1 != 0
    }
    /// Returns the highest installed expansion pack number, scanning 32 down to 1 with `is_expansion_pack_installed`, or 0 if none is installed.
    pub fn get_current_expansion_pack(&self) -> u32 {
        (1..=32).rev().find(|&n| self.is_expansion_pack_installed(n)).unwrap_or(0)
    }
    /// mFlagsWhichEPsInstalled.
    pub fn expansion_mask() -> u32 {
        THREAD_STATE.with(|tls| tls.eps_installed.get())
    }
    /// mFeatureSet, ascending.
    pub fn enabled_features() -> Vec<u32> {
        THREAD_STATE.with(|tls| tls.feature_set.borrow().iter().copied().collect())
    }
}

/// `StaticInit`'s RegisterShutdownCallbackFunction(StaticShutdown, 0), once,
/// for the app's shutdown list: the callback of the app's `ShutdownCallback` (its `key` is
/// None, a port closure). Since the split (step 3a) the app wraps it: the struct is avenue's.
pub fn take_pending_shutdown_callback() -> Option<Rc<dyn Fn()>> {
    THREAD_STATE.with(|tls| tls.pending_shutdown.replace(false)).then(|| {
        Rc::new(|| {
            FeatureManager::static_shutdown();
        }) as Rc<dyn Fn()>
    })
}

/// Module-level setup: header constants are defined once where their types live, and the feature set starts empty.
pub fn global_init() {
    THREAD_STATE.with(|_| ());
}

impl Object for FeatureManager {
    // Interface query: the base interface id (1) and the feature-manager interface id both return this object. The typed query does not add a reference, because the `Rc` is the reference.
    // Adding a reference increments the count. Releasing decrements the count and returns it if it was 2 or more. Otherwise the manager shuts down and is dropped (the last `Rc`'s drop), and the release returns 0.
    framework::interfaces! { FeatureManager [ref_count => |o| { FeatureManager::shutdown(o); }] {
        dyn Object,
        dyn FeatureManagerInterface,
    } }
}

impl FeatureManagerInterface for FeatureManager {
    fn init(&self) -> bool {
        FeatureManager::init(self)
    }
    fn shutdown(&self) -> bool {
        FeatureManager::shutdown(self)
    }
    fn is_feature_enabled(&self, feature_id: u32) -> bool {
        FeatureManager::is_feature_enabled(self, feature_id)
    }
    fn is_expansion_pack_installed(&self, pack_number: i32) -> bool {
        FeatureManager::is_expansion_pack_installed(self, pack_number.cast_unsigned())
    }
    fn get_current_expansion_pack(&self) -> i32 {
        FeatureManager::get_current_expansion_pack(self).cast_signed()
    }
}

#[cfg(test)]
mod tests_behaviour;
