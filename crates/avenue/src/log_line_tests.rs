//! The game's log lines never panic: a closed output pipe is not worth the running city.

use std::io;
use std::path::Path;

/// A stream whose reader is gone, as the launcher's pipe is once the launcher has quit.
struct ClosedPipe;

impl io::Write for ClosedPipe {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

/// Behaviour: a log line goes out whole with its line break; written into a closed pipe it is dropped and the call
/// returns. Why: Avenue-only; `eprintln!` panics when the write fails ("failed printing to stderr"), so closing the
/// launcher that started the game crashed the game at its next log line and the unsaved city was lost.
#[test]
fn a_log_line_into_a_closed_pipe_is_dropped() {
    let mut kept = Vec::new();
    crate::write_line(&mut kept, format_args!("avenue: {} of {}", 3, 4));
    assert_eq!(kept, b"avenue: 3 of 4\n");
    crate::write_line(&mut ClosedPipe, format_args!("avenue: the launcher is gone"));
}

/// The part of a source file the game runs: everything before its inline test module (`#[cfg(test)]` on a
/// `mod <name> {`). A `#[cfg(test)]` on anything else (a test-only variant, a helper) does not end it.
fn game_code(text: &str) -> &str {
    let mut from = 0;
    while let Some(at) = text[from..].find("#[cfg(test)]").map(|at| from + at) {
        let after = text[at + "#[cfg(test)]".len()..].trim_start();
        let item = after.lines().next().unwrap_or_default();
        let item = item.strip_prefix("pub ").or_else(|| item.strip_prefix("pub(crate) ")).unwrap_or(item);
        if item.starts_with("mod ") && item.trim_end().ends_with('{') {
            return &text[..at];
        }
        from = at + 1;
    }
    text
}

/// Every print macro of the standard library (`eprintln!`, `eprint!`, `println!`, `print!`) the game's code (the
/// library and the `avenue` binary, tests left out) calls, as `file:line`.
fn panicking_prints(dir: &Path, found: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(Result::ok).map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                panicking_prints(&path, found);
            }
            continue;
        }
        if !name.ends_with(".rs") || name == "tests.rs" || name.ends_with("_tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (number, line) in game_code(&text).lines().enumerate() {
            let line = line.trim_start();
            if line.starts_with("//") {
                continue;
            }
            let called = ["eprintln!", "eprint!", "println!", "print!"].iter().any(|print| {
                line.match_indices(print).any(|(at, _)| {
                    !line[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        && line[at + print.len()..].starts_with('(')
                })
            });
            if called {
                found.push(format!("{}:{}", path.display(), number + 1));
            }
        }
    }
}

/// Behaviour: no code the game runs writes with a print macro that panics on a failed write; it writes with
/// [`crate::log_line!`] (or `writeln!` with the result ignored) instead. Why: see
/// `a_log_line_into_a_closed_pipe_is_dropped`; one forgotten `eprintln!` on a hot path brings the crash back.
#[test]
fn the_game_never_prints_with_a_panicking_macro() {
    let mut found = Vec::new();
    // cargo test runs from the package directory.
    panicking_prints(Path::new("src"), &mut found);
    assert!(found.is_empty(), "{} print macros that panic on a closed pipe:\n{}", found.len(), found.join("\n"));
}
