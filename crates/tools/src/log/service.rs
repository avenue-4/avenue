//! Log messages go to every registered back end whose level for the message's group is greater than the message level. Output from other threads, or produced while a back end is writing, is queued and replayed on the main thread.
//! Dispatch uses a re-entrancy counter and drains the queue by recursion, which leads to two deliberate quirks: a message logged from inside a back end's `output` is delivered **twice**, and when two or more such messages are queued at once, only the first is delivered (twice) and the rest are dropped by the depth limit. See the `reentrant_*` tests.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, ThreadId};

use framework::system_service::SystemServiceInterface;

use crate::ids::*;
use crate::log::backend::{CiKey, DefaultOutputBackEnd, LogStream, OutputBackEnd, TracingOutputBackEnd};
use crate::log::levels::{self, level_description};
use crate::options::OptionSource;

/// `Log::cService::DeferredOutputData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeferredOutputData {
    pub group: String,
    pub level: i32,
    pub text: String,
}

struct State {
    /// `f30`: messages produced on the main thread while a back end was writing.
    reentrant: VecDeque<DeferredOutputData>,
    /// `f48`: messages produced on other threads (drained by `on_tick`).
    other_threads: VecDeque<DeferredOutputData>,
    /// `f60`.
    back_ends: Vec<Arc<dyn OutputBackEnd>>,
    /// `f78` (`cLessString`: case-insensitive).
    group_levels: BTreeMap<CiKey, i32>,
    /// `f90`.
    default_level: i32,
    /// `f94`.
    initialized: bool,
    /// `f98`: every group seen by `output` (`set<ibasic_string>`: `memcmp`,
    /// case-sensitive — "Sim" and "sim" are two entries).
    groups: BTreeSet<String>,
    /// `fa0`: names of back ends added by name (case-sensitive, like `f98`).
    back_end_names: BTreeSet<String>,
    /// `fb8`.
    dispatching: bool,
    /// `fbc`.
    depth: u32,
    /// `fc0` (0 until `Init`, so before `Init` every thread counts as "other").
    main_thread: Option<ThreadId>,
}

pub struct LogService {
    service_id: u32,
    running: bool,
    state: Mutex<State>,
    /// Stand-in for `GetFrameWork()->CommandLine()`, which the original
    /// `Init` reads on its own; the host sets it before the framework calls
    /// `SystemServiceInterface::init`.
    options: Mutex<Option<Box<dyn OptionSource + Send + Sync>>>,
}

impl Default for LogService {
    fn default() -> Self {
        Self::new()
    }
}

/// What `Output` keeps after its `vsnprintf` into 1024 bytes and the 1025-byte
/// retry: at most 1024 bytes (cut back to a char boundary in Rust). The buffer
/// then travels as a C string (`OutputLowLevel(const char*)`, `strlen` in
/// `DeferredOutputData` and in the back ends), so it also ends at the first
/// NUL a `%c` may have put in it.
fn truncate_formatted(mut s: String) -> String {
    if let Some(nul) = s.find('\0') {
        s.truncate(nul);
    }
    if s.len() > LOG_FORMAT_BUFFER {
        let mut cut = LOG_FORMAT_BUFFER;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

impl LogService {
    pub fn new() -> Self {
        Self {
            service_id: SID_LOG_SERVICE,
            running: false,
            state: Mutex::new(State {
                reentrant: VecDeque::new(),
                other_threads: VecDeque::new(),
                back_ends: Vec::new(),
                group_levels: BTreeMap::new(),
                default_level: LEVEL_DEFAULT,
                initialized: false,
                groups: BTreeSet::new(),
                back_end_names: BTreeSet::new(),
                dispatching: false,
                depth: 0,
                main_thread: None,
            }),
            options: Mutex::new(None),
        }
    }

    /// Where `Init()` reads `filterLevel`/`logLevel` (the framework command
    /// line in the original). Without it `Init()` applies no option.
    pub fn set_option_source(&self, options: Option<Box<dyn OptionSource + Send + Sync>>) {
        *self.options.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = options;
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The interface lookup: IID [`IID_LOG_SERVICE`] plus the system-service ones.
    pub fn supports_interface(iid: u32) -> bool {
        matches!(iid, IID_LOG_SERVICE | IID_SYSTEM_SERVICE | 1)
    }

    pub fn is_initialized(&self) -> bool {
        self.lock().initialized
    }

    // ------------------------------------------------------- back ends --

    /// `AddOutputBackEnd(name, be)`. Fails if that exact name was already
    /// used (the name set compares with `memcmp`: "File" and "file" are two
    /// names; names stay reserved until `Shutdown`, even after
    /// `RemoveAllOutputBackEnds`). Copies the service's levels into the back end.
    pub fn add_output_back_end(&self, name: &str, be: Arc<dyn OutputBackEnd>) -> bool {
        let (default_level, groups) = {
            let mut st = self.lock();
            if !st.back_end_names.insert(name.to_string()) {
                return false;
            }
            (st.default_level, st.group_levels.clone())
        };
        be.set_name(name);
        be.set_output_level(None, default_level);
        for (g, l) in &groups {
            be.set_output_level(Some(g.as_str()), *l);
        }
        self.lock().back_ends.push(be);
        true
    }

    /// `RemoveOutputBackEnd(name)`: the exact name must be in the name set;
    /// then the **first** back end whose name matches with `strcasecmp` is
    /// removed (with "File" and "file" both registered, removing "file" drops
    /// whichever came first) and the exact name leaves the set.
    pub fn remove_output_back_end(&self, name: &str) -> bool {
        let mut st = self.lock();
        if !st.back_end_names.contains(name) {
            return false;
        }
        let Some(pos) = st.back_ends.iter().position(|b| b.name().eq_ignore_ascii_case(name)) else {
            return false;
        };
        st.back_ends.remove(pos);
        st.back_end_names.remove(name)
    }

    /// `AddOutputStream(name, stream, timestamp, &be)`: wraps the stream in a
    /// [`DefaultOutputBackEnd`] and adds it. Returns the back end even when
    /// the name was taken (the original also returns true then).
    pub fn add_output_stream(&self, name: &str, stream: Box<dyn LogStream>, timestamp: bool) -> Arc<dyn OutputBackEnd> {
        let be: Arc<dyn OutputBackEnd> = Arc::new(DefaultOutputBackEnd::new(name, Some(stream), timestamp));
        let n = be.name();
        self.add_output_back_end(&n, be.clone());
        be
    }

    /// `RemoveAllOutputBackEnds()` — clears the list only; the name set is kept.
    pub fn remove_all_output_back_ends(&self) {
        self.lock().back_ends.clear();
    }

    /// `GetOutputBackEnd(name)`: exact name in the set, then the first back
    /// end whose name matches with `strcasecmp`.
    pub fn get_output_back_end(&self, name: &str) -> Option<Arc<dyn OutputBackEnd>> {
        let st = self.lock();
        if !st.back_end_names.contains(name) {
            return None;
        }
        st.back_ends.iter().find(|b| b.name().eq_ignore_ascii_case(name)).cloned()
    }

    /// `OutputBackEndList()`: names registered through `AddOutputBackEnd`,
    /// in `memcmp` order.
    pub fn output_back_end_list(&self) -> Vec<String> {
        self.lock().back_end_names.iter().cloned().collect()
    }

    /// Every back end currently attached (including the unnamed default one).
    pub fn back_ends(&self) -> Vec<Arc<dyn OutputBackEnd>> {
        self.lock().back_ends.clone()
    }

    /// `GroupList()`: groups seen by `output`/`output_level`, case-sensitive,
    /// in `memcmp` order.
    pub fn group_list(&self) -> Vec<String> {
        self.lock().groups.iter().cloned().collect()
    }

    // ---------------------------------------------------------- levels --

    /// `SetOutputLevel(backEndName, group, level)`.
    /// * `back_end == None`: update the service table (`group == None` clears it
    ///   and sets the default) and forward to every back end;
    /// * otherwise only that back end.
    pub fn set_output_level(&self, back_end: Option<&str>, group: Option<&str>, level: i32) {
        match back_end {
            None => {
                let back_ends = {
                    let mut st = self.lock();
                    match group {
                        None => {
                            st.group_levels.clear();
                            st.default_level = level;
                        }
                        Some(g) => {
                            st.group_levels.insert(CiKey::new(g), level);
                        }
                    }
                    st.back_ends.clone()
                };
                for be in back_ends {
                    be.set_output_level(group, level);
                }
            }
            Some(name) => {
                if let Some(be) = self.get_output_back_end(name) {
                    be.set_output_level(group, level);
                }
            }
        }
    }

    pub fn filter_level_from_string(&self, s: Option<&str>) -> i32 {
        levels::filter_level_from_string(s)
    }
    pub fn string_from_filter_level(&self, n: i32) -> &'static str {
        levels::string_from_filter_level(n)
    }
    pub fn log_level_from_string(&self, s: Option<&str>) -> i32 {
        levels::log_level_from_string(s)
    }
    pub fn string_from_log_level(&self, n: i32) -> &'static str {
        levels::string_from_log_level(n)
    }

    /// `DumpOutputLevels(stream)`.
    pub fn dump_output_levels(&self, out: &mut dyn Write) {
        let (default_level, groups, back_ends) = {
            let st = self.lock();
            (st.default_level, st.group_levels.clone(), st.back_ends.clone())
        };
        let mut s = String::new();
        s.push_str("All Backends:\n");
        s.push_str("-------------\n");
        s.push_str("All unspecified groups showing ");
        s.push_str(&level_description(default_level));
        s.push('\n');
        for (g, l) in &groups {
            s.push_str("Group '");
            s.push_str(g.as_str());
            s.push_str("' showing ");
            s.push_str(&level_description(*l));
            s.push('\n');
        }
        s.push_str("-------------\n");
        let _ = out.write_all(s.as_bytes());
        for be in back_ends {
            be.dump_output_levels(out);
        }
    }

    // ---------------------------------------------------------- output --

    /// `Output(group, fmt, ...)`: level 0. Ignored before `Init`.
    pub fn output(&self, group: &str, args: fmt::Arguments<'_>) {
        self.output_level(group, 0, args);
    }

    /// `OutputLevel(group, level, fmt, ...)`. Ignored before `Init`. The text
    /// is cut at 1024 bytes. (The original re-uses a consumed `va_list` for
    /// messages that long, printing garbage arguments; we print the real ones.)
    pub fn output_level(&self, group: &str, level: i32, args: fmt::Arguments<'_>) {
        {
            let mut st = self.lock();
            if !st.initialized {
                return;
            }
            st.groups.insert(group.to_string());
        }
        let text = truncate_formatted(fmt::format(args));
        self.output_low_level(group, level, &text);
    }

    /// `OutputLowLevel(group, level, text)`.
    pub fn output_low_level(&self, group: &str, level: i32, text: &str) {
        let mut st = self.lock();
        if st.main_thread != Some(thread::current().id()) {
            st.other_threads.push_back(DeferredOutputData { group: group.into(), level, text: text.into() });
            return;
        }
        if st.dispatching {
            st.reentrant.push_back(DeferredOutputData { group: group.into(), level, text: text.into() });
            return;
        }
        st.depth += 1;
        if st.depth >= LOG_MAX_DEPTH {
            st.depth -= 1;
            return;
        }
        // The original walks the live std::list, unlocking around each call:
        // a back end appended during the dispatch still gets this message,
        // one removed further down does not.
        let mut next = 0usize;
        while let Some(be) = st.back_ends.get(next).cloned() {
            st.dispatching = true;
            drop(st);
            if be.should_output_level(group, level) {
                be.output(group, level, text);
            }
            st = self.lock();
            st.dispatching = false;
            // Go on after `be` wherever it sits now (entries before it may
            // have been removed). If it removed itself — a freed node the
            // original would follow — go on with whatever took its place.
            let upto = next.min(st.back_ends.len().saturating_sub(1));
            next = match st.back_ends.get(..=upto).and_then(|s| s.iter().rposition(|b| Arc::ptr_eq(b, &be))) {
                Some(p) => p + 1,
                None => next,
            };
        }
        while let Some(d) = st.reentrant.front().cloned() {
            drop(st);
            self.output_low_level(&d.group, d.level, &d.text);
            st = self.lock();
            if !st.reentrant.is_empty() {
                st.reentrant.pop_front();
            }
        }
        st.depth -= 1;
    }

    /// Messages waiting for `on_tick` (other threads).
    pub fn pending_count(&self) -> usize {
        self.lock().other_threads.len()
    }

    // ------------------------------------------------------- lifecycle --

    /// `Init()` as the framework calls it: options come from
    /// [`Self::set_option_source`] (none set = no option applied).
    ///
    /// Unlike the original game, this crate has no framework handle. The original `Init` also
    /// ends by adding the service to the framework tick list, and `Shutdown` starts by removing it.
    /// Here, whoever adds the service must put it in the tick list, or messages logged from other
    /// threads are never replayed.
    pub fn init_service(&self) -> bool {
        let options = self.options.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.init_with_options(options.as_deref().map(|o| o as &dyn OptionSource))
    }

    /// `Init()`: captures the main thread, adds the default back end when
    /// there is none, applies the `filterLevel` and `logLevel` options
    /// (`group=level` or bare `level` tokens separated by `:`).
    pub fn init_with_options(&self, options: Option<&dyn OptionSource>) -> bool {
        {
            let mut st = self.lock();
            if st.initialized {
                return true;
            }
            st.main_thread = Some(thread::current().id());
            if st.back_ends.is_empty() {
                st.back_ends.push(Arc::new(TracingOutputBackEnd::new()));
            }
        }
        if let Some(opts) = options {
            if let Some(v) = opts.option_value(OPTION_FILTER_LEVEL) {
                self.apply_level_option(&v, levels::filter_level_from_string);
            }
            if let Some(v) = opts.option_value(OPTION_LOG_LEVEL) {
                self.apply_level_option(&v, levels::log_level_from_string);
            }
        }
        self.lock().initialized = true;
        true
    }

    fn apply_level_option(&self, value: &str, parse: fn(Option<&str>) -> i32) {
        let mut rest = value.to_string();
        while let Some(token) = split_token_separated(&mut rest, ':') {
            match token.find('=') {
                Some(eq) => {
                    let group = &token[..eq];
                    let level = parse(Some(&token[eq + 1..]));
                    self.set_output_level(None, Some(group), level);
                }
                None => self.set_output_level(None, None, parse(Some(&token))),
            }
        }
    }

    /// `Shutdown()`: drops every back end and both name sets.
    pub fn shutdown_service(&self) -> bool {
        let mut st = self.lock();
        if !st.initialized {
            return true;
        }
        st.initialized = false;
        st.back_ends.clear();
        st.groups.clear();
        st.back_end_names.clear();
        true
    }

    /// `OnTick()`: replays, on the main thread, what other threads logged.
    pub fn tick(&self) -> bool {
        let mut st = self.lock();
        while let Some(d) = st.other_threads.pop_front() {
            drop(st);
            self.output_low_level(&d.group, d.level, &d.text);
            st = self.lock();
        }
        true
    }
}

/// Splits off the next token: skips leading separators, returns the text up to the next separator, and removes it along with the separator run. The last token takes the rest of the string. Returns `None` when nothing is left.
pub fn split_token_separated(s: &mut String, sep: char) -> Option<String> {
    loop {
        if let Some(p) = s.find(sep) {
            let after = s[p..].find(|c| c != sep).map_or(s.len(), |q| p + q);
            if p != 0 {
                let token = s[..p].to_string();
                s.replace_range(..after, "");
                return Some(token);
            }
            s.replace_range(..after, "");
        } else {
            if s.is_empty() {
                return None;
            }
            return Some(std::mem::take(s));
        }
    }
}

impl SystemServiceInterface for LogService {
    fn service_id(&self) -> u32 {
        self.service_id
    }
    fn set_service_id(&mut self, id: u32) {
        self.service_id = id;
    }
    fn service_priority(&self) -> i32 {
        LOG_SERVICE_PRIORITY
    }
    fn service_tick_priority(&self) -> i32 {
        LOG_SERVICE_PRIORITY
    }
    fn is_service_running(&self) -> bool {
        self.running
    }
    fn set_service_running(&mut self, running: bool) {
        self.running = running;
    }
    fn init(&mut self) -> bool {
        self.init_service()
    }
    fn shutdown(&mut self) -> bool {
        self.shutdown_service()
    }
    fn on_tick(&mut self, _elapsed: u32) -> bool {
        self.tick()
    }
}

impl framework::accessor::ServiceObject for LogService {}

/// `gzlog!(service, "Group", "fmt", args...)` = `Output(group, fmt, ...)`;
/// `gzlog!(service, "Group", level = n, "fmt", args...)` = `OutputLevel`.
#[macro_export]
macro_rules! gzlog {
    ($svc:expr, $group:expr, level = $lvl:expr, $($arg:tt)+) => {
        $svc.output_level($group, $lvl, format_args!($($arg)+))
    };
    ($svc:expr, $group:expr, $($arg:tt)+) => {
        $svc.output($group, format_args!($($arg)+))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_tokens() {
        let mut s = "::a=b::c:".to_string();
        assert_eq!(split_token_separated(&mut s, ':').as_deref(), Some("a=b"));
        assert_eq!(split_token_separated(&mut s, ':').as_deref(), Some("c"));
        assert_eq!(split_token_separated(&mut s, ':'), None);
        let mut s = "solo".to_string();
        assert_eq!(split_token_separated(&mut s, ':').as_deref(), Some("solo"));
        assert_eq!(s, "");
    }

    #[test]
    fn truncation_at_1024() {
        let s = truncate_formatted("a".repeat(2000));
        assert_eq!(s.len(), 1024);
        let s = truncate_formatted("é".repeat(600)); // 1200 bytes, boundary at even offsets
        assert_eq!(s.len(), 1024);
    }
}
