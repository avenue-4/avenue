//! The level, subsystem and text of each line the Console shows.
//!
//! A line the engine writes with its leveled logger (`framework::log`, `[WARN]  [mods] message`) carries its own
//! level and subsystem. Any other line is classified by what it says, in this order: danger (`panic`, `fatal`,
//! `refused`, `tampered`, `corrupt`, `blocked`), debug chatter (`não portado`, `[radio]`, `playing voices`),
//! errors (`error`, `failed`), warnings (`warn`, `skipping`, `fallback`), and info for the rest. Danger comes
//! first so a crash is never hidden as chatter; "0 errors" and "no warnings" are not problems. Its subsystem is
//! a leading `[name]`, else `engine` for the engine's output and `launcher` for the launcher's own lines.

use serde::Serialize;

/// How serious a line is, from routine detail to an alert. Same five levels as `framework::log::Level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
    Danger,
}

/// A line taken apart for the Console.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    pub level: LogLevel,
    /// The subsystem, lowercase (`engine`, `mods`, `launcher`, `radio`, ...).
    pub target: String,
    /// The line without its level tag and subsystem.
    pub message: String,
}

impl LogLevel {
    /// The level of an uppercase tag (`WARN`), as the engine's logger writes it.
    fn from_tag(tag: &str) -> Option<LogLevel> {
        match tag {
            "DEBUG" => Some(LogLevel::Debug),
            "INFO" => Some(LogLevel::Info),
            "WARN" => Some(LogLevel::Warn),
            "ERROR" => Some(LogLevel::Error),
            "DANGER" => Some(LogLevel::Danger),
            _ => None,
        }
    }
}

/// Text that marks engine chatter: unported stubs, radio and mixer traces.
const DEBUG_MARKERS: &[&str] = &["não portado", "nao portado", "not ported", "[radio]", "playing voices"];
/// Words that mark a crash, a refused or tampered mod, or broken data.
const DANGER_WORDS: &[&str] = &[
    "panic",
    "panicked",
    "fatal",
    "refused",
    "refusing",
    "tampered",
    "corrupt",
    "corrupted",
    "corruption",
    "blocked",
    "segfault",
    "sigsegv",
    "sigabrt",
    "sigbus",
    "sigill",
    "aborted",
    "aborting",
];
const DANGER_PHRASES: &[&str] = &["stack overflow", "segmentation fault", "out of memory", "access violation"];
/// Words that mark a failed operation.
const ERROR_WORDS: &[&str] = &["error", "errors", "failed", "failure", "fails", "cannot", "can't", "couldn't"];
const ERROR_PHRASES: &[&str] = &["could not", "unable to"];
/// Words that mark something unexpected the game works around.
const WARN_WORDS: &[&str] = &[
    "warn",
    "warning",
    "warnings",
    "skipping",
    "fallback",
    "deprecated",
    "missing",
    "ignored",
    "ignoring",
    "retrying",
];
const WARN_PHRASES: &[&str] = &["falling back"];
/// A word before an error or warning word that says there is none ("0 errors", "no warnings").
const NONE_WORDS: &[&str] = &["0", "no", "zero", "without"];

/// The longest leading `[name]` read as a subsystem.
const MAX_TARGET_LEN: usize = 24;

/// The level, subsystem and text of one line of `stream` (`stdout`, `stderr` or `launcher`).
pub fn classify(stream: &str, line: &str) -> Classified {
    let default_target = if stream == "launcher" { "launcher" } else { "engine" };
    if let Some((level, rest)) = leveled(line) {
        let (target, message) = leading_target(rest).unwrap_or((default_target.to_owned(), rest));
        return Classified { level, target, message: message.to_owned() };
    }
    let (target, message) = match line.strip_prefix("avenue: ") {
        Some(rest) => ("engine".to_owned(), rest),
        None => leading_target(line).unwrap_or((default_target.to_owned(), line)),
    };
    Classified { level: level_of_text(line), target, message: message.to_owned() }
}

/// A line that starts with a level tag (`[WARN]`): the level and the rest, trimmed.
fn leveled(line: &str) -> Option<(LogLevel, &str)> {
    let (tag, rest) = line.trim_start().strip_prefix('[')?.split_once(']')?;
    Some((LogLevel::from_tag(tag)?, rest.trim_start()))
}

/// A line that starts with a short `[name]`: the name, lowercase, and the rest, trimmed.
fn leading_target(line: &str) -> Option<(String, &str)> {
    let (name, rest) = line.trim_start().strip_prefix('[')?.split_once(']')?;
    let ok = !name.is_empty()
        && name.len() <= MAX_TARGET_LEN
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-.:".contains(c));
    ok.then(|| (name.to_ascii_lowercase(), rest.trim_start()))
}

/// The level of a line that has no tag, from what it says.
fn level_of_text(line: &str) -> LogLevel {
    let lower = line.to_lowercase();
    let words: Vec<&str> =
        lower.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '\'')).filter(|w| !w.is_empty()).collect();
    let has_word = |set: &[&str], negatable: bool| {
        words
            .iter()
            .enumerate()
            .any(|(i, w)| set.contains(w) && !(negatable && i > 0 && NONE_WORDS.contains(&words[i - 1])))
    };
    let has_phrase = |set: &[&str]| set.iter().any(|p| lower.contains(p));
    if has_word(DANGER_WORDS, false) || has_phrase(DANGER_PHRASES) {
        LogLevel::Danger
    } else if has_phrase(DEBUG_MARKERS) {
        LogLevel::Debug
    } else if has_word(ERROR_WORDS, true) || has_phrase(ERROR_PHRASES) {
        LogLevel::Error
    } else if has_word(WARN_WORDS, true) || has_phrase(WARN_PHRASES) {
        LogLevel::Warn
    } else {
        LogLevel::Info
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(line: &str) -> LogLevel {
        classify("stderr", line).level
    }

    #[test]
    fn leveled_lines_keep_their_level_and_subsystem() {
        let c = classify("stderr", "[WARN]  [mods] skipping x: not trusted");
        assert_eq!(
            c,
            Classified { level: LogLevel::Warn, target: "mods".into(), message: "skipping x: not trusted".into() }
        );
        assert_eq!(classify("stderr", "[DANGER] [security] mod tampered").level, LogLevel::Danger);
        assert_eq!(classify("stderr", "[ERROR] [render] lost").target, "render");
        // The tag wins over the words: an info line that says "error" is still info.
        let c = classify("stderr", "[INFO]  [engine] 0 errors, error_reports ready");
        assert_eq!((c.level, c.target.as_str()), (LogLevel::Info, "engine"));
        // A tag without a subsystem: the stream's.
        let c = classify("stdout", "[DEBUG] voices: 3");
        assert_eq!(c, Classified { level: LogLevel::Debug, target: "engine".into(), message: "voices: 3".into() });
    }

    #[test]
    fn engine_chatter_is_debug() {
        assert_eq!(level("avenue: não portado: cSC4Foo (bar)"), LogLevel::Debug);
        assert_eq!(level("[radio] next song: track 4"), LogLevel::Debug);
        assert_eq!(level("[sound] playing voices: 12"), LogLevel::Debug);
        assert_eq!(level("avenue: sInit failed; not ported: Foo"), LogLevel::Debug);
    }

    #[test]
    fn crashes_and_refusals_are_danger() {
        for line in [
            "thread 'main' panicked at src/main.rs:10:5:",
            "fatal: out of memory",
            "[mods] refused giant_city: native code needs the player's trust",
            "[mods] giant_city 0.1.0 was tampered with",
            "save file corrupt: bad checksum",
            "[security] blocked a write outside the mod folder",
            "[radio] panic in decoder",
        ] {
            assert_eq!(level(line), LogLevel::Danger, "{line}");
        }
    }

    #[test]
    fn failures_are_errors_and_workarounds_are_warnings() {
        for line in
            ["avenue: html ui: error: bad style", "[lua] script failed", "could not open the region", "cannot read x"]
        {
            assert_eq!(level(line), LogLevel::Error, "{line}");
        }
        for line in ["warning: old driver", "[mods] skipping nam: missing data", "avenue: using the fallback font"] {
            assert_eq!(level(line), LogLevel::Warn, "{line}");
        }
    }

    #[test]
    fn normal_startup_lines_are_info_and_counts_of_zero_are_not_problems() {
        for line in [
            "avenue: screen 1512x982 (native)",
            "[mods] loaded autosave 0.1.0 (native)",
            "[mods] 4 enabled, 0 errors, no warnings",
            "[boot] error_reports module ready",
            "[intro] skipped (-intro:off)",
            "",
        ] {
            assert_eq!(level(line), LogLevel::Info, "{line}");
        }
    }

    #[test]
    fn the_subsystem_comes_from_a_leading_tag_else_the_stream() {
        let c = classify("stdout", "[Mods] loaded autosave");
        assert_eq!((c.target.as_str(), c.message.as_str()), ("mods", "loaded autosave"));
        let c = classify("stderr", "avenue: region screen up");
        assert_eq!((c.target.as_str(), c.message.as_str()), ("engine", "region screen up"));
        let c = classify("launcher", "$ avenue -w");
        assert_eq!((c.target.as_str(), c.message.as_str()), ("launcher", "$ avenue -w"));
        // A bracket that is not a short name stays part of the message.
        let c = classify("stdout", "[a very long bracketed phrase with spaces] x");
        assert_eq!((c.target.as_str(), c.message.as_str()), ("engine", "[a very long bracketed phrase with spaces] x"));
    }

    #[test]
    fn levels_serialize_lowercase_and_are_ordered() {
        assert_eq!(serde_json::to_string(&LogLevel::Danger).unwrap(), "\"danger\"");
        assert!(LogLevel::Debug < LogLevel::Info && LogLevel::Info < LogLevel::Warn);
        assert!(LogLevel::Warn < LogLevel::Error && LogLevel::Error < LogLevel::Danger);
    }
}
