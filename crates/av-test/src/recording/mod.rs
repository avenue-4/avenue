//! Recordings of the game: what `run.py --script` wrote for a case, kept in git
//! under `recordings/scenarios/<case>/` so that a differential run needs no game process
//! (docs: `scenarios/README.md`, "Recordings"; plan: validation system S4).
//!
//! ```text
//! recordings/
//!   PROVENANCE          sha256 of the game binary + one `batch` line per recording session
//!   journal.tsv         one line per recorder attempt (journal.rs); makes the recorder resumable
//!   outside-git.tsv     path, sha256, size of the png/wav/pcm files kept in recordings/outside/ (not in git)
//!   scenarios/<case>/   key.toml, steps.txt, result.txt, dump-NNN.txt, ui-*.txt, values.txt, unstable.txt
//! ```
//!
//! `<case>` is the case id ([`key::case_id`]): the file's path under `scenarios/` without `.lua` and with `/` as
//! `.` for a scenario that runs whole, the family case's name for a case of a generated family (the same
//! names `--trace` uses for its directories, except that the file id keeps the directory).
//!
//! The key (`key.rs`) is the sha256 of everything the recording depends on: the case's script, the prelude and
//! every library reached through `use()`, the argument line, the fixture file and the source of the
//! dylib (the e2e C sources). The game binary is not in the key (it would make every case stale on a
//! patch, and there is none): `PROVENANCE` names it, and a mismatch is reported once, not per case.
//!
//! Status of a case (`store.rs`): `fresh` (key equal), `stale` (a key exists and differs; the reasons are
//! listed), `missing` (no recording) or `imported` (a keyless entry: evidence recorded before keys existed,
//! comparable but not provably current). Stale and missing cases get a request file in
//! `target/recording-requests/<case>.toml` (`requests.rs`); `tools/sc4record.py` takes the queue to the game.
//!
//! Runner mode: `--list-recordings` prints the status of every planned item and writes the requests;
//! `--request-all` queues fresh and imported cases too (to re-record them).

pub mod journal;
pub mod key;
pub mod requests;
pub mod store;

use std::collections::BTreeMap;
use std::path::Path;

use crate::runner::Item;

/// The flat TOML subset the recording files use: `name = "text"` / `name = 123` lines, then an optional
/// `[files]` table of `"path" = "sha256"` lines. (No dependency for it: the files are written and read by
/// this module and by tools/sc4record.py only.)
pub mod lite {
    use super::BTreeMap;

    pub fn quote(s: &str) -> String {
        let mut o = String::from("\"");
        for c in s.chars() {
            match c {
                '\\' => o.push_str("\\\\"),
                '"' => o.push_str("\\\""),
                '\n' => o.push_str("\\n"),
                c => o.push(c),
            }
        }
        o.push('"');
        o
    }

    fn unquote(s: &str) -> String {
        let s = s.trim();
        let Some(inner) = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else { return s.to_string() };
        let mut o = String::new();
        let mut it = inner.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                o.push(c);
                continue;
            }
            match it.next() {
                Some('n') => o.push('\n'),
                Some(x) => o.push(x),
                None => o.push('\\'),
            }
        }
        o
    }

    /// Splits `"a" = "b"` / `a = b` at the first `=` outside the quoted left side.
    fn split_pair(line: &str) -> Option<(String, String)> {
        let l = line.trim_start();
        let eq = if l.starts_with('"') {
            let mut esc = false;
            let mut close = None;
            for (i, c) in l.char_indices().skip(1) {
                if esc {
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    close = Some(i);
                    break;
                }
            }
            let close = close?;
            close + l[close..].find('=')?
        } else {
            l.find('=')?
        };
        Some((unquote(&l[..eq]), unquote(&l[eq + 1..])))
    }

    /// (top-level pairs, `[files]` pairs). Comments (`#`) and blank lines are skipped.
    pub fn parse(text: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let (mut top, mut files) = (BTreeMap::new(), BTreeMap::new());
        let mut in_files = false;
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if t.starts_with('[') {
                in_files = t == "[files]";
                continue;
            }
            if let Some((k, v)) = split_pair(t) {
                if in_files {
                    files.insert(k, v)
                } else {
                    top.insert(k, v)
                };
            }
        }
        (top, files)
    }

    pub fn write(top: &[(&str, String)], files: &BTreeMap<String, String>) -> String {
        use std::fmt::Write as _;
        let mut o = String::new();
        for (k, v) in top {
            // Numbers are written bare, everything else quoted.
            if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) {
                let _ = writeln!(o, "{k} = {v}");
            } else {
                let _ = writeln!(o, "{k} = {}", quote(v));
            }
        }
        if !files.is_empty() {
            o.push_str("\n[files]\n");
            for (k, v) in files {
                let _ = writeln!(o, "{} = {}", quote(k), quote(v));
            }
        }
        o
    }
}

/// What `--list-recordings` found for one item.
pub struct Listed {
    pub key: key::Key,
    pub status: store::Status,
}

/// `--list-recordings`: one line per planned item (status, case id, reasons), the requests written to the
/// queue, a summary line. `all` queues every case (`--request-all`). Returns the cases that need a request.
pub fn report(items: &[Item], repo: &Path, all: bool) -> Vec<Listed> {
    let env = key::Env::new(repo);
    let store = store::Store::of(&repo.join("recordings"));
    let queue = requests::directory(repo);
    let attempts = journal::read(&repo.join("recordings").join(journal::FILE));
    use std::fmt::Write as _;
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut need = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for item in items {
        let k = key::compute(&env, item);
        if !ids.insert(k.id.clone()) {
            continue; // the same case planned twice (two filters)
        }
        let status = store.status(&k);
        *counts.entry(status.word()).or_default() += 1;
        let mut line = format!("{:<8} {}", status.word(), k.id);
        if let store::Status::Stale(why) = &status {
            let _ = write!(line, "  ({})", why.join(", "));
        }
        if let Some(last) = journal::last_for(&attempts, &k.id).filter(|e| e.outcome != "ok") {
            let _ = write!(line, "  [last recorder attempt: {} on {}]", last.outcome, last.utc);
        }
        println!("{line}");
        let queued = all || matches!(status, store::Status::Stale(_) | store::Status::Missing);
        if queued {
            let reason = match &status {
                store::Status::Stale(why) => format!("stale: {}", why.join(", ")),
                store::Status::Missing => "missing".to_string(),
                _ => "requested".to_string(),
            };
            if let Err(e) = requests::write(&queue, &requests::Request::new(&k, item, &reason)) {
                eprintln!("recording: cannot write the request for {}: {e}", k.id);
            }
            need.push(Listed { key: k, status });
        } else {
            requests::remove(&queue, &k.id); // recorded since
        }
    }
    println!(
        "\nrecordings: {} fresh, {} stale, {} missing, {} imported; {} request(s) in {}",
        counts.get("fresh").unwrap_or(&0),
        counts.get("stale").unwrap_or(&0),
        counts.get("missing").unwrap_or(&0),
        counts.get("imported").unwrap_or(&0),
        need.len(),
        queue.display()
    );
    if let Some(msg) = store.binary_mismatch(&env) {
        println!("recordings: {msg}");
    }
    need
}

#[cfg(test)]
mod tests;
