//! Avenue's leveled log lines on stderr. Avenue-only.
//!
//! Every record is one line, `[LEVEL] [target] message`, with the level tag padded so the targets line up:
//!
//! ```text
//! [DEBUG] [audio] playing voices: 12
//! [INFO]  [engine] region screen up
//! [WARN]  [mods] skipping visual_clarity: not trusted
//! [ERROR] [render] surface configure failed
//! [DANGER] [security] mod package tampered
//! ```
//!
//! The launcher's Console reads the same format back ([`parse_line`] is the reference) to colour and filter the
//! engine's output. The lowest level written comes from `AVENUE_LOG` (`debug`, `info`, `warn`, `error` or
//! `danger`; `info` when unset or unknown) and can be changed at run time with [`set_level`].
//!
//! ```ignore
//! framework::av_info!("engine", "screen {w}x{h}");
//! framework::av_warn!("mods", "skipping {id}: {reason}");
//! ```
//!
//! Logging never changes what the game does: it only writes to stderr, so deterministic runs stay bit-exact.

use std::fmt;
use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};

/// The environment variable naming the lowest level written.
pub const ENV: &str = "AVENUE_LOG";

/// The level used when [`ENV`] is unset or names no level.
pub const DEFAULT_LEVEL: Level = Level::Info;

/// How serious a record is, from routine detail to an alert the player must see.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Detail for developers (per-frame or per-sound chatter). Hidden by default.
    Debug,
    /// Normal progress: startup steps, loaded data, the screen size.
    Info,
    /// Something unexpected the game works around (a fallback, a skipped file).
    Warn,
    /// An operation failed; the game goes on without it.
    Error,
    /// A crash, a refused or tampered mod, corrupt data: something the player must look at.
    Danger,
}

impl Level {
    /// Every level, from the least to the most serious.
    pub const ALL: [Level; 5] = [Level::Debug, Level::Info, Level::Warn, Level::Error, Level::Danger];

    /// The lowercase name `AVENUE_LOG` takes (`"warn"`).
    pub const fn name(self) -> &'static str {
        match self {
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
            Level::Danger => "danger",
        }
    }

    /// The uppercase tag a line starts with, without brackets (`"WARN"`).
    pub const fn tag(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
            Level::Danger => "DANGER",
        }
    }

    const fn to_u8(self) -> u8 {
        self as u8 + 1
    }

    const fn from_u8(v: u8) -> Option<Level> {
        match v {
            1 => Some(Level::Debug),
            2 => Some(Level::Info),
            3 => Some(Level::Warn),
            4 => Some(Level::Error),
            5 => Some(Level::Danger),
            _ => None,
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Level {
    type Err = UnknownLevel;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        parse_level(s).ok_or_else(|| UnknownLevel(s.to_owned()))
    }
}

/// A level name that is none of the five.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownLevel(pub String);

impl fmt::Display for UnknownLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown log level {:?} (expected debug, info, warn, error or danger)", self.0)
    }
}

impl std::error::Error for UnknownLevel {}

/// The level a name stands for, ignoring case and surrounding spaces. `warning`, `err`, `trace` and `critical`
/// are accepted as the obvious levels; anything else is `None`.
pub fn parse_level(name: &str) -> Option<Level> {
    match name.trim().to_ascii_lowercase().as_str() {
        "debug" | "trace" => Some(Level::Debug),
        "info" => Some(Level::Info),
        "warn" | "warning" => Some(Level::Warn),
        "error" | "err" => Some(Level::Error),
        "danger" | "critical" | "fatal" => Some(Level::Danger),
        _ => None,
    }
}

/// The level an `AVENUE_LOG` value selects: [`DEFAULT_LEVEL`] when unset, empty or unknown.
pub fn level_from_env_value(value: Option<&str>) -> Level {
    value.and_then(parse_level).unwrap_or(DEFAULT_LEVEL)
}

/// The lowest level written; 0 until the first read of [`ENV`].
static LEVEL: AtomicU8 = AtomicU8::new(0);

/// The lowest level written: [`set_level`]'s value, else `AVENUE_LOG` read once, else [`DEFAULT_LEVEL`].
pub fn current_level() -> Level {
    if let Some(level) = Level::from_u8(LEVEL.load(Ordering::Relaxed)) {
        return level;
    }
    let level = level_from_env_value(std::env::var(ENV).ok().as_deref());
    // A concurrent `set_level` wins over the environment.
    match LEVEL.compare_exchange(0, level.to_u8(), Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => level,
        Err(set) => Level::from_u8(set).unwrap_or(level),
    }
}

/// Changes the lowest level written for the rest of the process (a settings switch, a test).
pub fn set_level(level: Level) {
    LEVEL.store(level.to_u8(), Ordering::Relaxed);
}

/// Whether a record at `level` is written now.
pub fn should_log(level: Level) -> bool {
    level >= current_level()
}

/// The target a record is filed under: lowercase, one word of letters, digits, `_`, `-`, `.` or `:`; `avenue`
/// when nothing usable is left.
fn clean_target(target: &str) -> String {
    let t: String = target
        .trim()
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .map(|c| if c.is_ascii_alphanumeric() || "_-.:".contains(c) { c } else { '_' })
        .collect();
    if t.trim_matches('_').is_empty() { "avenue".to_owned() } else { t }
}

/// One record as written, without the line break: `[LEVEL] [target] message`. Line breaks inside the message
/// are written as `\n` / `\r` so a record never spans two lines.
pub fn format_line(level: Level, target: &str, message: impl fmt::Display) -> String {
    let tag = format!("[{}]", level.tag());
    let message = message.to_string();
    let message =
        if message.contains(['\n', '\r']) { message.replace('\r', "\\r").replace('\n', "\\n") } else { message };
    format!("{tag:<7} [{}] {message}", clean_target(target))
}

/// A line in the [`format_line`] format, taken apart: level, target, message. `None` for any other line.
pub fn parse_line(line: &str) -> Option<(Level, &str, &str)> {
    let rest = line.trim_start().strip_prefix('[')?;
    let (tag, rest) = rest.split_once(']')?;
    let level = Level::ALL.into_iter().find(|l| l.tag() == tag)?;
    let rest = rest.trim_start().strip_prefix('[')?;
    let (target, message) = rest.split_once(']')?;
    if target.is_empty() || target.contains(char::is_whitespace) {
        return None;
    }
    Some((level, target, message.strip_prefix(' ').unwrap_or(message)))
}

/// Writes one record to stderr when [`should_log`] allows it. The line is written in one piece, so records of
/// different threads never interleave. A closed stderr is ignored.
pub fn log(level: Level, target: &str, message: fmt::Arguments<'_>) {
    if !should_log(level) {
        return;
    }
    let mut line = format_line(level, target, message);
    line.push('\n');
    let _ = std::io::stderr().lock().write_all(line.as_bytes());
}

/// Writes a record at a [`Level`] given at run time: `av_log!(level, "target", "format", args...)`.
#[macro_export]
macro_rules! av_log {
    ($level:expr, $target:expr, $($arg:tt)+) => {{
        let level: $crate::log::Level = $level;
        if $crate::log::should_log(level) {
            $crate::log::log(level, $target, ::core::format_args!($($arg)+));
        }
    }};
}

/// A [`Debug`](crate::log::Level::Debug) record: `av_debug!("audio", "playing voices: {n}")`.
#[macro_export]
macro_rules! av_debug {
    ($target:expr, $($arg:tt)+) => { $crate::av_log!($crate::log::Level::Debug, $target, $($arg)+) };
}

/// An [`Info`](crate::log::Level::Info) record: `av_info!("engine", "screen {w}x{h}")`.
#[macro_export]
macro_rules! av_info {
    ($target:expr, $($arg:tt)+) => { $crate::av_log!($crate::log::Level::Info, $target, $($arg)+) };
}

/// A [`Warn`](crate::log::Level::Warn) record: `av_warn!("mods", "skipping {id}")`.
#[macro_export]
macro_rules! av_warn {
    ($target:expr, $($arg:tt)+) => { $crate::av_log!($crate::log::Level::Warn, $target, $($arg)+) };
}

/// An [`Error`](crate::log::Level::Error) record: `av_error!("render", "surface lost: {e}")`.
#[macro_export]
macro_rules! av_error {
    ($target:expr, $($arg:tt)+) => { $crate::av_log!($crate::log::Level::Error, $target, $($arg)+) };
}

/// A [`Danger`](crate::log::Level::Danger) record: `av_danger!("security", "{id} was tampered with")`.
#[macro_export]
macro_rules! av_danger {
    ($target:expr, $($arg:tt)+) => { $crate::av_log!($crate::log::Level::Danger, $target, $($arg)+) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_ordered_from_debug_to_danger() {
        let mut sorted = Level::ALL;
        sorted.sort();
        assert_eq!(sorted, Level::ALL);
        assert!(Level::Debug < Level::Info && Level::Info < Level::Warn);
        assert!(Level::Warn < Level::Error && Level::Error < Level::Danger);
        for level in Level::ALL {
            assert_eq!(Level::from_u8(level.to_u8()), Some(level));
        }
        assert_eq!(Level::from_u8(0), None, "0 means not read yet");
    }

    #[test]
    fn level_names_parse_in_any_case_and_unknown_names_are_rejected() {
        for level in Level::ALL {
            assert_eq!(parse_level(level.name()), Some(level));
            assert_eq!(parse_level(level.tag()), Some(level));
            assert_eq!(level.name().parse::<Level>(), Ok(level));
            assert_eq!(level.to_string(), level.name());
        }
        assert_eq!(parse_level("  Warning "), Some(Level::Warn));
        assert_eq!(parse_level("trace"), Some(Level::Debug));
        assert_eq!(parse_level("critical"), Some(Level::Danger));
        assert_eq!(parse_level(""), None);
        assert_eq!(parse_level("verbose"), None);
        assert!("loud".parse::<Level>().unwrap_err().to_string().contains("\"loud\""));
    }

    #[test]
    fn the_environment_value_defaults_to_info() {
        assert_eq!(level_from_env_value(None), Level::Info);
        assert_eq!(level_from_env_value(Some("")), Level::Info);
        assert_eq!(level_from_env_value(Some("nonsense")), Level::Info);
        assert_eq!(level_from_env_value(Some("debug")), Level::Debug);
        assert_eq!(level_from_env_value(Some("DANGER")), Level::Danger);
    }

    #[test]
    fn lines_align_the_target_column_after_the_level_tag() {
        assert_eq!(format_line(Level::Info, "engine", "region screen up"), "[INFO]  [engine] region screen up");
        assert_eq!(format_line(Level::Warn, "mods", "skipping x"), "[WARN]  [mods] skipping x");
        assert_eq!(format_line(Level::Error, "render", "lost"), "[ERROR] [render] lost");
        assert_eq!(format_line(Level::Danger, "security", "tampered"), "[DANGER] [security] tampered");
        assert_eq!(format_line(Level::Debug, "audio", format_args!("voices: {}", 3)), "[DEBUG] [audio] voices: 3");
    }

    #[test]
    fn a_record_stays_on_one_line_and_targets_are_cleaned() {
        assert_eq!(format_line(Level::Error, "lua", "line 1\nline 2\r\n"), "[ERROR] [lua] line 1\\nline 2\\r\\n");
        assert_eq!(format_line(Level::Info, " Html UI ", "x"), "[INFO]  [html_ui] x");
        assert_eq!(format_line(Level::Info, "", "x"), "[INFO]  [avenue] x");
        assert_eq!(format_line(Level::Info, "]]", "x"), "[INFO]  [avenue] x");
    }

    #[test]
    fn formatted_lines_parse_back() {
        for level in Level::ALL {
            let line = format_line(level, "mods", "loaded autosave 0.1.0 [native]");
            assert_eq!(parse_line(&line), Some((level, "mods", "loaded autosave 0.1.0 [native]")));
        }
        assert_eq!(parse_line("[WARN] [mods]"), Some((Level::Warn, "mods", "")));
        for other in ["avenue: region screen up", "[mods] loaded x", "[NOTICE] [x] y", "[INFO] no target", ""] {
            assert_eq!(parse_line(other), None, "{other:?}");
        }
    }

    /// The only test that touches the process-wide level, so parallel tests never see it change.
    #[test]
    fn set_level_filters_records_below_it() {
        set_level(Level::Warn);
        assert_eq!(current_level(), Level::Warn);
        assert!(!should_log(Level::Debug) && !should_log(Level::Info));
        assert!(should_log(Level::Warn) && should_log(Level::Error) && should_log(Level::Danger));
        // The macros compile with and without arguments, and skip filtered records.
        crate::av_debug!("test", "hidden {}", 1);
        crate::av_info!("test", "hidden");
        set_level(Level::Danger);
        assert!(!should_log(Level::Error));
        crate::av_warn!("test", "hidden");
        crate::av_error!("test", "hidden {}", "too");
        set_level(DEFAULT_LEVEL);
        assert!(should_log(Level::Info) && !should_log(Level::Debug));
        crate::av_danger!("test", "written by the test on purpose");
        crate::av_log!(Level::Info, "test", "written by the test on purpose");
    }
}
