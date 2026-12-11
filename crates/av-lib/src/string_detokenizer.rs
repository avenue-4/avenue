//! cSCStringDetokenizer, cSCStringDetokenizerDefault: port of the original game module (sheet R1-O0-11).

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::{EngineString, Object, PersistResourceKey, StringDetokenizer_Method, StringDetokenizerInterface};

/// `strncasecmp` of libc in the C locale: `tolower` byte by byte, stops at the first NUL.
fn strncasecmp(a: &[u8], b: &[u8], n: usize) -> i32 {
    for k in 0..n {
        let (x, y) = (a[k].to_ascii_lowercase(), b[k].to_ascii_lowercase());
        if x != y {
            return i32::from(x) - i32::from(y);
        }
        if x == 0 {
            break;
        }
    }
    0
}

/// Compares two strings case-insensitively over the length of the shorter one. On a tie, the shorter string sorts first.
pub fn case_insensitive_string_compare(a: &EngineString, b: &EngineString) -> bool {
    let (a, b) = (a.as_str().as_bytes(), b.as_str().as_bytes());
    let r = strncasecmp(a, b, a.len().min(b.len()));
    if r == 0 {
        return a.len() < b.len();
    }
    r < 0
}

/// Map key ordered case-insensitively, the comparator used by the maps `token_values` and
/// `token_methods`.
pub struct CaseInsensitiveKey(pub EngineString);

impl Ord for CaseInsensitiveKey {
    fn cmp(&self, other: &Self) -> Ordering {
        if case_insensitive_string_compare(&self.0, &other.0) {
            Ordering::Less
        } else if case_insensitive_string_compare(&other.0, &self.0) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    }
}

impl PartialOrd for CaseInsensitiveKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for CaseInsensitiveKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for CaseInsensitiveKey {}

/// `cSCStringDetokenizer::tMethodDef`: a replacement callback and its client data.
#[allow(non_camel_case_types, reason = "the original's nested struct name")]
#[derive(Clone, Copy, Debug)]
pub struct StringDetokenizerMethodDef {
    pub method: StringDetokenizer_Method,
    pub data: *mut c_void,
}

/// The three token containers are released together when the detokenizer is dropped; no custom teardown is needed.
pub struct StringDetokenizer {
    /// Maps each token to its replacement value.
    pub token_values: RefCell<BTreeMap<CaseInsensitiveKey, EngineString>>,
    /// Maps each token to its replacement method.
    pub token_methods: RefCell<BTreeMap<CaseInsensitiveKey, StringDetokenizerMethodDef>>,
    /// A set of fallback methods for unknown tokens, ordered by the method pointer only:
    /// the key is that pointer.
    pub unknown_token_methods: RefCell<BTreeMap<usize, StringDetokenizerMethodDef>>,
    pub html_clean_mode: Cell<bool>,
    /// The object's own `Rc` once [`StringDetokenizer::into_rc`] made it: what the interface lookup
    /// hands out.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for StringDetokenizer {
    fn default() -> Self {
        Self::new()
    }
}

impl StringDetokenizer {
    /// Starts with a refcount of 0, empty containers, and HTML clean mode off.
    pub fn new() -> Self {
        Self {
            token_values: RefCell::new(BTreeMap::new()),
            token_methods: RefCell::new(BTreeMap::new()),
            unknown_token_methods: RefCell::new(BTreeMap::new()),
            html_clean_mode: Cell::new(false),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }

    /// The object as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Static helper: copies the text up to the first NUL, escaping `&`, `<`, `"` and `>`, and writes it back.
    pub fn make_html_clean(s: &mut EngineString) {
        let mut out = String::with_capacity(s.as_str().len());
        for c in s.as_str().chars() {
            match c {
                '\0' => break,
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '"' => out.push_str("&quot;"),
                '>' => out.push_str("&gt;"),
                c => out.push(c),
            }
        }
        let out = EngineString::from_str(&out);
        s.copy_from(&out);
    }
}

impl Object for StringDetokenizer {
    // Querying interface id 1 or 0x8a2c3240 returns this object with a reference added.
    framework::interfaces! { StringDetokenizer {
        dyn Object,
        dyn av_iface::StringDetokenizerInterface,
    } }
}

impl StringDetokenizerInterface for StringDetokenizer {
    /// Returns true.
    fn init(&self) -> bool {
        true
    }
    /// Returns true.
    fn shutdown(&self) -> bool {
        true
    }
    /// Stores the replacement value for a token key. An existing key keeps its original spelling; only the value is replaced.
    fn set_token_replacement_value(&self, token: &EngineString, replacement: &EngineString) {
        let key = CaseInsensitiveKey(EngineString::from_str(token.as_str()));
        let mut map = self.token_values.borrow_mut();
        map.entry(key).or_default().copy_from(replacement);
    }
    /// Stores the replacement method and its client data for a token key, replacing any previous entry.
    fn set_token_replacement_method(
        &self,
        token: &EngineString,
        method: StringDetokenizer_Method,
        client_data: *mut c_void,
    ) {
        let key = CaseInsensitiveKey(EngineString::from_str(token.as_str()));
        let def = StringDetokenizerMethodDef { method, data: client_data };
        *self.token_methods.borrow_mut().entry(key).or_insert(def) = def;
    }
    /// The unknown-token methods are ordered by method pointer only. Adding inserts a method only if it is not already present, so the first client data is kept. Removing (`false`) erases by method pointer.
    fn add_unknown_token_replacement_method(
        &self,
        method: StringDetokenizer_Method,
        client_data: *mut c_void,
        add: bool,
    ) {
        let mut set = self.unknown_token_methods.borrow_mut();
        let key = method as usize;
        if add {
            set.entry(key).or_insert(StringDetokenizerMethodDef { method, data: client_data });
        } else {
            set.remove(&key);
        }
    }
    /// Forwards to `perform_detokenize`.
    fn detokenize(&self, string: &EngineString, out_string: &mut EngineString) -> bool {
        self.perform_detokenize(string, out_string)
    }
    /// Looks up the text stored under a persistent resource key. Returns false if it is not found; otherwise detokenizes it into the output and releases the resource. The resource manager is not null-checked.
    fn detokenize_key(&self, key: &PersistResourceKey, out_string: &mut EngineString) -> bool {
        let Some(res) = av_iface::sl::get_resource::<dyn framework::string::StringInterface>(key) else {
            return false;
        };
        let s = EngineString::from_str(&res.to_char());
        self.perform_detokenize(&s, out_string)
    }
    /// Sets HTML clean mode.
    fn set_html_clean_mode(&self, enabled: bool) {
        self.html_clean_mode.set(enabled);
    }
    /// Returns HTML clean mode.
    fn get_html_clean_mode(&self) -> bool {
        self.html_clean_mode.get()
    }
    /// Works on a copy of the input. Without `#`, the output is the input and the result is true.
    /// Otherwise each `##` becomes one NUL byte, searching from the start each round. Then, starting from the position of the first `#` found before that collapse, each `#token#` is cut out, trimmed, converted with `convert_token`, and its result appended. Text between tokens is copied; an unpaired `#` and what follows are kept as-is.
    /// The start position is not recomputed after collapsing, so in `a##b#x#` the text `b` is treated as a token.
    /// Finally every NUL becomes `#` and the result is copied to the output. Returns true only if every token converted.
    fn perform_detokenize(&self, input: &EngineString, out_string: &mut EngineString) -> bool {
        let mut s: Vec<u8> = input.as_str().as_bytes().to_vec();
        let first = find_byte(&s, b'#', 0);
        if first >= s.len() {
            out_string.copy_from(input);
            return true;
        }
        while let Some(i) = s.windows(2).position(|w| w == b"##") {
            s.remove(i);
            s[i] = 0;
        }
        let mut acc: Vec<u8> = Vec::new();
        let mut ok = true;
        let mut start = 0usize;
        let mut pos = first;
        if pos < s.len() {
            loop {
                let n = (s.len() - start).min(pos - start);
                acc.extend_from_slice(&s[start..start + n]);
                let next = find_byte(&s, b'#', pos + 1);
                if next >= s.len() {
                    acc.extend_from_slice(&s[pos..]);
                    start = s.len();
                    break;
                }
                let tok_len = (s.len() - (pos + 1)).min(next - pos - 1);
                let mut tok = from_bytes(&s[pos + 1..pos + 1 + tok_len]);
                trim(&mut tok);
                let mut val = EngineString::new();
                if !self.convert_token(&tok, &mut val) {
                    ok = false;
                }
                acc.extend_from_slice(val.as_str().as_bytes());
                start = next + 1;
                pos = find_byte(&s, b'#', start);
                if pos >= s.len() {
                    break;
                }
            }
        }
        if s.len() > start {
            acc.extend_from_slice(&s[start..]);
        }
        for b in &mut acc {
            if *b == 0 {
                *b = b'#';
            }
        }
        out_string.copy_from(&from_bytes(&acc));
        ok
    }
    /// Converts one token. The value map is checked first, then the method map. If that has no entry or its method returns false, each unknown-token method is tried in set order until one returns true.
    /// If none succeeds, the token text itself is copied to the output and the result is false. HTML clean mode, when on, is applied to the output in every case.
    /// Callbacks run with no borrow held, so they may call back into the detokenizer; the unknown-token set is iterated over a snapshot.
    fn convert_token(&self, token: &EngineString, out_string: &mut EngineString) -> bool {
        let key = CaseInsensitiveKey(EngineString::from_str(token.as_str()));
        let value = self.token_values.borrow().get(&key).map(|v| EngineString::from_str(v.as_str()));
        let done = if let Some(v) = value {
            out_string.copy_from(&v);
            true
        } else {
            let method = self.token_methods.borrow().get(&key).copied();
            let mut done = method.is_some_and(|m| (m.method)(token, out_string, m.data));
            if !done {
                let unknown: Vec<_> = self.unknown_token_methods.borrow().values().copied().collect();
                done = unknown.iter().any(|m| (m.method)(token, out_string, m.data));
            }
            if !done {
                out_string.copy_from(token);
            }
            done
        };
        if self.html_clean_mode.get() {
            Self::make_html_clean(out_string);
        }
        done
    }
}

/// `std::string::find(char, pos)`: npos (here `usize::MAX`) when absent or `pos` past the end.
fn find_byte(s: &[u8], c: u8, pos: usize) -> usize {
    if pos >= s.len() {
        return usize::MAX;
    }
    s[pos..].iter().position(|&b| b == c).map_or(usize::MAX, |i| pos + i)
}

/// Builds a string from bytes cut at ASCII boundaries (`#`, NUL) of valid UTF-8.
fn from_bytes(b: &[u8]) -> EngineString {
    EngineString::from_str(std::str::from_utf8(b).expect("cut at ASCII bytes"))
}

// Trims only spaces and tabs from both ends, not the full Unicode whitespace that `str::trim` (used by `EngineString::trim`) removes.
fn trim(s: &mut EngineString) {
    let t = s.as_str().trim_matches(|c| c == ' ' || c == '\t');
    let t = EngineString::from_str(t);
    s.copy_from(&t);
}

/// The detokenizer preloaded with the game's tokens. Dropping it releases the five token strings and the base.
pub struct StringDetokenizerDefault {
    pub base: StringDetokenizer,
    /// The text "City".
    pub city: RefCell<EngineString>,
    /// The text "Mayor".
    pub mayor: RefCell<EngineString>,
    /// The text "Year".
    pub year: RefCell<EngineString>,
    /// The text "Population".
    pub population: RefCell<EngineString>,
    /// The text "Region".
    pub region: RefCell<EngineString>,
    /// The object's own `Rc` once [`StringDetokenizerDefault::into_rc`] made it.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for StringDetokenizerDefault {
    fn default() -> Self {
        Self::new()
    }
}

impl StringDetokenizerDefault {
    pub fn new() -> Self {
        Self {
            base: StringDetokenizer::new(),
            city: RefCell::new(EngineString::new()),
            mayor: RefCell::new(EngineString::new()),
            year: RefCell::new(EngineString::new()),
            population: RefCell::new(EngineString::new()),
            region: RefCell::new(EngineString::new()),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }

    /// The object as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Static callback: the client data is the detokenizer object, which handles the token by calling `default_replacement_function`.
    pub fn default_replacement_function_static(
        token: &EngineString,
        out: &mut EngineString,
        client_data: *mut c_void,
    ) -> bool {
        // SAFETY: Init registers `self` as the client data, and the object outlives the
        // detokenizer's registrations (they live in its own base).
        let this = unsafe { &*(client_data as *const StringDetokenizerDefault) };
        this.default_replacement_function(token, out)
    }

    /// Matches the token case-insensitively against City, Mayor, Year, Population and Region, in that order:
    /// - City and Mayor: the city name or mayor name is written to the output.
    /// - Year: the current simulation year is formatted as a number using the language utility, with the year sign-extended.
    /// - Population: the language utility is fetched first, then the residential population is read and formatted as a number.
    /// - Region: the nation name of the active region is written to the output.
    ///   Returns false if the token matches none of these or the service it needs is missing; otherwise true. A missing the game service, active region or language utility panics rather than returning false.
    pub fn default_replacement_function(&self, token: &EngineString, out: &mut EngineString) -> bool {
        // MakeNumberString writes into the StringInterface& itself: the port's goes through a String.
        fn make_number_string(value: i32, out: &mut EngineString) {
            let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
            let mut s = out.as_str().to_string();
            lu.make_number_string(i64::from(value), &mut s);
            *out = EngineString::from_str(&s);
        }
        if self.city.borrow().is_equal(token, false) {
            let Some(city) = ctx().try_city() else { return false };
            city.get_city_name(out);
        } else if self.mayor.borrow().is_equal(token, false) {
            let Some(city) = ctx().try_city() else { return false };
            city.get_mayor_name(out);
        } else if self.year.borrow().is_equal(token, false) {
            let Some(sim) = ctx().try_simulator() else { return false };
            let mut year = 0i32;
            sim.get_sim_date_fields(Some(&mut year), None, None, None, None);
            make_number_string(year, out);
        } else if self.population.borrow().is_equal(token, false) {
            let Some(res) = ctx().try_residential_sim() else { return false };
            // Fetches the language utility before reading the population; panics if it is missing.
            let lu = av_win::controls::value_support::language_utility().expect("RZ::LM()->GetLanguageUtility(0)");
            let pop = res.get_population();
            let mut s = out.as_str().to_string();
            lu.make_number_string(i64::from(pop), &mut s);
            *out = EngineString::from_str(&s);
        } else if self.region.borrow().is_equal(token, false) {
            let sc4 = ctx().sc4();
            let Some(nation) = sc4.get_nation() else { return false };
            let region = nation.get_active_region().expect("cISC4Nation::GetActiveRegion");
            out.copy_from(&region.get_name());
        } else {
            return false;
        }
        true
    }
}

impl Object for StringDetokenizerDefault {
    // Interface querying is inherited unchanged from the base detokenizer.
    framework::interfaces! { StringDetokenizerDefault {
        dyn Object,
        dyn av_iface::StringDetokenizerInterface,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&self.base),
            framework::refcount::Op::Release => framework::refcount::release(&self.base),
            framework::refcount::Op::Get => framework::refcount::get(&self.base),
        }
    }
}

impl StringDetokenizerInterface for StringDetokenizerDefault {
    /// Registers the default tokens City, Mayor, Year, Population and Region, in that order. Each token string is set, then bound to the default replacement function with this object as client data. Returns true.
    fn init(&self) -> bool {
        let data = std::ptr::from_ref::<Self>(self) as *mut c_void;
        let tokens = [
            (&self.city, "City"),
            (&self.mayor, "Mayor"),
            (&self.year, "Year"),
            (&self.population, "Population"),
            (&self.region, "Region"),
        ];
        for (cell, name) in tokens {
            *cell.borrow_mut() = EngineString::from_str(name);
            self.set_token_replacement_method(&cell.borrow(), Self::default_replacement_function_static, data);
        }
        true
    }
    framework::delegate! { to self.base;
        fn shutdown(&self) -> bool;
        fn set_token_replacement_value(&self, token: &EngineString, replacement: &EngineString);
        fn set_token_replacement_method(&self, token: &EngineString, method: StringDetokenizer_Method, user_data: *mut c_void);
        fn add_unknown_token_replacement_method(&self, method: StringDetokenizer_Method, user_data: *mut c_void, enabled: bool);
        fn detokenize(&self, string: &EngineString, out_string: &mut EngineString) -> bool;
        fn detokenize_key(&self, key: &PersistResourceKey, out_string: &mut EngineString) -> bool;
        fn set_html_clean_mode(&self, html_clean_mode: bool);
        fn get_html_clean_mode(&self) -> bool;
        fn perform_detokenize(&self, string: &EngineString, out_string: &mut EngineString) -> bool;
        fn convert_token(&self, string: &EngineString, out_string: &mut EngineString) -> bool;
    }
}
