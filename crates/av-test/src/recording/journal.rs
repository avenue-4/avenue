//! `recordings/journal.tsv`: one line per attempt of tools/sc4record.py, appended as the recorder goes, so
//! a recording session of hours can be stopped and resumed: a case whose key is already recorded is
//! skipped, a case whose last attempt failed is listed by `--list-recordings` with the outcome.
//!
//! Columns: `utc  case  key  outcome  secs  runs  note` (tab separated; outcome `ok`, `fail`, `timeout`,
//! `crash`; key is the request's key).

use std::io::Write;
use std::path::Path;

pub const FILE: &str = "journal.tsv";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub utc: String,
    pub case: String,
    pub key: String,
    pub outcome: String,
    pub secs: u64,
    pub runs: u32,
    pub note: String,
}

pub fn parse(text: &str) -> Vec<Entry> {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some(Entry {
                utc: f.next()?.to_string(),
                case: f.next()?.to_string(),
                key: f.next()?.to_string(),
                outcome: f.next()?.to_string(),
                secs: f.next()?.parse().ok()?,
                runs: f.next()?.parse().ok()?,
                note: f.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

pub fn read(path: &Path) -> Vec<Entry> {
    std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default()
}

pub fn line(e: &Entry) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        e.utc,
        e.case,
        e.key,
        e.outcome,
        e.secs,
        e.runs,
        e.note.replace(['\t', '\n'], " ")
    )
}

pub fn append(path: &Path, e: &Entry) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(line(e).as_bytes())
}

/// The latest attempt for a case.
pub fn last_for<'a>(entries: &'a [Entry], case: &str) -> Option<&'a Entry> {
    entries.iter().rev().find(|e| e.case == case)
}

/// True when the latest attempt for `case` recorded exactly `key` successfully (the resume test).
pub fn done(entries: &[Entry], case: &str, key: &str) -> bool {
    last_for(entries, case).is_some_and(|e| e.outcome == "ok" && e.key == key)
}
