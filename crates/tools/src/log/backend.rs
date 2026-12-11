//! Output back ends: the common back-end interface, the default back end, and [`TracingOutputBackEnd`].

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering as AtomicOrdering};

use crate::ids::{DEFAULT_BACKEND_NAME_PREFIX, LEVEL_DEFAULT, LOG_LINE_STACK_LIMIT, LOG_SEPARATOR};
use crate::log::levels::{level_description, tracing_level};

/// Key ordering that is ASCII case-insensitive: both strings are lowercased, compared bytewise, then by length. Used by the group-to-level maps in the service and back end. Keeps the spelling it was created with.
/// The service's group-name and back-end-name sets are **not** case-insensitive. They are ordinary byte-wise string sets (the string type differs only in its allocator), so their ordering is case-sensitive.
#[derive(Debug, Clone)]
pub struct CiKey(pub String);

impl CiKey {
    pub fn new(s: &str) -> Self {
        Self(s.to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Ord for CiKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let a = self.0.bytes().map(|c| c.to_ascii_lowercase());
        let b = other.0.bytes().map(|c| c.to_ascii_lowercase());
        a.cmp(b)
    }
}
impl PartialOrd for CiKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for CiKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for CiKey {}

/// `Log::cIOutputBackEnd` (IID [`crate::ids::IID_LOG_OUTPUT_BACKEND`]).
/// Methods take `&self`: back ends are shared (`AutoRefCount`) between the
/// service and whoever created them.
pub trait OutputBackEnd: Send + Sync {
    /// Returns true when the group's output level is above the given level.
    fn should_output_level(&self, group: &str, level: i32) -> bool {
        self.get_output_level(Some(group)) > level
    }
    /// Passing `None` for the group clears the per-group table and sets the default level.
    fn set_output_level(&self, group: Option<&str>, level: i32);
    /// Returns the level set for the group, or the default level if the group has none.
    fn get_output_level(&self, group: Option<&str>) -> i32;
    fn dump_output_levels(&self, out: &mut dyn Write);
    /// The service calls this only when `should_output_level` returned true.
    fn output(&self, group: &str, level: i32, text: &str);
    fn set_name(&self, name: &str);
    fn name(&self) -> String;
}

#[derive(Debug)]
struct LevelTable {
    groups: BTreeMap<CiKey, i32>,
    default_level: i32,
}

/// The state every back end shares (`cOutputBackEnd` fields `f8` map, `f24`
/// default level `0x7FFFFFFF`, `f30` name).
#[derive(Debug)]
pub struct OutputBackEndBase {
    levels: Mutex<LevelTable>,
    name: Mutex<String>,
}

impl Default for OutputBackEndBase {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputBackEndBase {
    pub fn new() -> Self {
        Self {
            levels: Mutex::new(LevelTable { groups: BTreeMap::new(), default_level: LEVEL_DEFAULT }),
            name: Mutex::new(String::new()),
        }
    }

    pub fn set_output_level(&self, group: Option<&str>, level: i32) {
        let mut t = self.levels.lock().unwrap();
        match group {
            None => {
                t.groups.clear();
                t.default_level = level;
            }
            Some(g) => {
                t.groups.insert(CiKey::new(g), level);
            }
        }
    }

    pub fn get_output_level(&self, group: Option<&str>) -> i32 {
        let t = self.levels.lock().unwrap();
        group.and_then(|g| t.groups.get(&CiKey::new(g)).copied()).unwrap_or(t.default_level)
    }

    /// `cOutputBackEnd::DumpOutputLevels`.
    pub fn dump_output_levels(&self, out: &mut dyn Write) {
        let t = self.levels.lock().unwrap();
        let name = self.name.lock().unwrap().clone();
        let mut s = String::new();
        s.push_str("Backend ");
        s.push_str(&name);
        s.push_str(":\n");
        s.push_str("-------------\n");
        s.push_str("All unspecified groups showing ");
        s.push_str(&level_description(t.default_level));
        s.push('\n');
        for (g, l) in &t.groups {
            s.push_str("Group '");
            s.push_str(g.as_str());
            s.push_str("' showing ");
            s.push_str(&level_description(*l));
            s.push('\n');
        }
        s.push_str("-------------\n");
        let _ = out.write_all(s.as_bytes());
    }

    pub fn set_name(&self, name: &str) {
        *self.name.lock().unwrap() = name.to_string();
    }

    pub fn name(&self) -> String {
        self.name.lock().unwrap().clone()
    }
}

/// `cDefaultOutputBackEnd::sInstantiationCount` (shared by every default back end).
static INSTANTIATION_COUNT: AtomicI32 = AtomicI32::new(0);

/// Next `"BackEnd%d"` name, as the no-argument constructor makes it.
pub fn next_default_backend_name() -> String {
    format!("{DEFAULT_BACKEND_NAME_PREFIX}{}", INSTANTIATION_COUNT.fetch_add(1, AtomicOrdering::Relaxed))
}

/// A text output stream as the back end uses it: writes text and flushes buffered output.
pub trait LogStream: Send {
    fn write_text(&mut self, bytes: &[u8]);
    fn flush(&mut self);
}

impl<W: Write + Send> LogStream for W {
    fn write_text(&mut self, bytes: &[u8]) {
        let _ = self.write_all(bytes);
    }
    fn flush(&mut self) {
        let _ = Write::flush(self);
    }
}

struct DefaultState {
    stream: Option<Box<dyn LogStream>>,
    /// `f64`, always 1.
    flush_interval: u32,
    /// `f68`.
    counter: u32,
}

/// `Log::cDefaultOutputBackEnd`: writes `[HH:MM:SS ]<group>: <text>` to a
/// stream (no newline added) and flushes after every message.
pub struct DefaultOutputBackEnd {
    base: OutputBackEndBase,
    /// `f58`.
    timestamp: bool,
    state: Mutex<DefaultState>,
}

impl DefaultOutputBackEnd {
    /// `cDefaultOutputBackEnd(const char* name, OStream*, bool timestamp)`.
    pub fn new(name: &str, stream: Option<Box<dyn LogStream>>, timestamp: bool) -> Self {
        let base = OutputBackEndBase::new();
        base.set_name(name);
        Self { base, timestamp, state: Mutex::new(DefaultState { stream, flush_interval: 1, counter: 0 }) }
    }

    pub fn has_timestamp(&self) -> bool {
        self.timestamp
    }

    /// `HH:MM:SS ` of the local time, through the original's 32-bit seconds
    /// count (see [`timestamp_seconds`]).
    pub fn timestamp_prefix() -> String {
        format_seconds_of_day(local_timestamp_seconds())
    }
}

/// Julian day of the time reference date, 1901-01-01 (day 0 plus 2415386).
pub const TIME_REF_JDAY: u32 = 2_415_386;

/// Seconds count the timestamp is derived from: days since the reference date times 86400, plus the seconds into the day, all in 32-bit integer arithmetic. It wraps from 2037-02-06 06:28:16 local time (the day after the maximum supported date); from then on the printed time is off by 2^32 mod 86400 = 23296 s. An invalid date (Julian day 0) gives 0.
pub fn timestamp_seconds(year: u32, month: u32, mday: u32, hour: u32, min: u32, sec: u32) -> u32 {
    let jday = framework::date::JulianDate::new(month, mday, year).jday();
    if jday == 0 {
        return 0;
    }
    jday.wrapping_sub(TIME_REF_JDAY)
        .wrapping_mul(86_400)
        .wrapping_add(hour.wrapping_mul(3600).wrapping_add(sec).wrapping_add(min.wrapping_mul(60)))
}

/// The digit arithmetic of `cDefaultOutputBackEnd::Output`.
pub fn format_seconds_of_day(secs: u32) -> String {
    let s = secs % 86400;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{}{}:{}{}:{}{} ", h / 10, h % 10, m / 10, m % 10, sec / 10, sec % 10)
}

/// `time` + `localtime_r` (`framework::os::localtime`), 0 when it fails.
fn local_timestamp_seconds() -> u32 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs().cast_signed());
    let Some(tm) = framework::os::localtime(t) else { return 0 };
    timestamp_seconds(
        (tm.year + 1900).cast_unsigned(),
        (tm.mon + 1).cast_unsigned(),
        tm.mday.cast_unsigned(),
        tm.hour.cast_unsigned(),
        tm.min.cast_unsigned(),
        tm.sec.cast_unsigned(),
    )
}

impl OutputBackEnd for DefaultOutputBackEnd {
    framework::delegate! { to self.base;
        fn set_output_level(&self, group: Option<&str>, level: i32);
        fn get_output_level(&self, group: Option<&str>) -> i32;
        fn dump_output_levels(&self, out: &mut dyn Write);
    }
    fn output(&self, group: &str, _level: i32, text: &str) {
        let mut st = self.state.lock().unwrap();
        let prefix = if self.timestamp { Self::timestamp_prefix() } else { String::new() };
        let Some(stream) = st.stream.as_mut() else { return };
        if prefix.len() + group.len() + text.len() + LOG_SEPARATOR.len() <= LOG_LINE_STACK_LIMIT {
            let mut line = Vec::with_capacity(prefix.len() + group.len() + 2 + text.len());
            line.extend_from_slice(prefix.as_bytes());
            line.extend_from_slice(group.as_bytes());
            line.extend_from_slice(LOG_SEPARATOR.as_bytes());
            line.extend_from_slice(text.as_bytes());
            stream.write_text(&line);
        } else {
            stream.write_text(prefix.as_bytes());
            stream.write_text(group.as_bytes());
            stream.write_text(LOG_SEPARATOR.as_bytes());
            stream.write_text(text.as_bytes());
        }
        let n = st.counter;
        st.counter = st.counter.wrapping_add(1);
        if n.is_multiple_of(st.flush_interval)
            && let Some(s) = st.stream.as_mut()
        {
            s.flush();
        }
    }
    framework::delegate! { to self.base;
        fn set_name(&self, name: &str);
        fn name(&self) -> String;
    }
}

/// Default back end. Messages of the form `"<group>: <text>"` are sent to standard output, which discards everything, so nothing is printed by default. Here the same message becomes a `tracing` event (target `"gzlog"`, fields `group` and `level`, message = text without its trailing newline). With no subscriber installed it is discarded just like the null stream; install a `tracing` subscriber to see it.
pub struct TracingOutputBackEnd {
    base: OutputBackEndBase,
}

impl TracingOutputBackEnd {
    /// Named `"BackEnd%d"` from the shared instantiation counter, like
    /// `cDefaultOutputBackEnd()`.
    pub fn new() -> Self {
        let base = OutputBackEndBase::new();
        base.set_name(&next_default_backend_name());
        Self { base }
    }
}

impl Default for TracingOutputBackEnd {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputBackEnd for TracingOutputBackEnd {
    framework::delegate! { to self.base;
        fn set_output_level(&self, group: Option<&str>, level: i32);
        fn get_output_level(&self, group: Option<&str>) -> i32;
        fn dump_output_levels(&self, out: &mut dyn Write);
    }
    fn output(&self, group: &str, level: i32, text: &str) {
        let msg = text.strip_suffix('\n').unwrap_or(text);
        match tracing_level(level) {
            tracing::Level::ERROR => tracing::event!(target: "gzlog", tracing::Level::ERROR, group, level, "{msg}"),
            tracing::Level::WARN => tracing::event!(target: "gzlog", tracing::Level::WARN, group, level, "{msg}"),
            tracing::Level::INFO => tracing::event!(target: "gzlog", tracing::Level::INFO, group, level, "{msg}"),
            tracing::Level::DEBUG => tracing::event!(target: "gzlog", tracing::Level::DEBUG, group, level, "{msg}"),
            _ => tracing::event!(target: "gzlog", tracing::Level::TRACE, group, level, "{msg}"),
        }
    }
    framework::delegate! { to self.base;
        fn set_name(&self, name: &str);
        fn name(&self) -> String;
    }
}

#[cfg(test)]
mod tests;
