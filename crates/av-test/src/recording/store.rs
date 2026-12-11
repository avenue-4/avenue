//! The recordings directory: one folder per case, the status of a case against its current key, the
//! normalisation of paths in the files, and the table of files kept outside git.

use std::path::{Path, PathBuf};

use super::key::{self, Env, Key};
use super::lite;

/// The table of files kept outside git, relative to the recordings directory.
pub const OUTSIDE: &str = "outside-git.tsv";
/// Where those files are, relative to the recordings directory (git-ignored): `outside/<case>/<file>`.
pub const OUTSIDE_DIR: &str = "outside";
pub const PROVENANCE: &str = "PROVENANCE";
pub const KEY_FILE: &str = "key.toml";

/// Placeholders the recorder writes in place of the machine's paths (and the comparator puts in the port's).
pub const OUT: &str = "<out>";
pub const REPO: &str = "<repo>";
pub const USER: &str = "<user>";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Fresh,
    /// A key exists and differs; why.
    Stale(Vec<String>),
    Missing,
    /// Keyless evidence imported from `scenarios/evidence/original-*`.
    Imported,
}

impl Status {
    pub fn word(&self) -> &'static str {
        match self {
            Status::Fresh => "fresh",
            Status::Stale(_) => "stale",
            Status::Missing => "missing",
            Status::Imported => "imported",
        }
    }
}

/// Files that stay out of git: pictures and sound.
pub fn is_outside(name: &str) -> bool {
    matches!(name.rsplit_once('.').map(|x| x.1), Some("png" | "wav" | "pcm"))
}

/// The text files of a run that a recording keeps (everything else is dropped or goes outside git).
// The names come from the runner in lower case; the comparison is deliberately exact.
#[allow(clippy::case_sensitive_file_extension_comparisons)]
pub fn is_recorded_text(name: &str) -> bool {
    name == "steps.txt"
        || name == "result.txt"
        || name == "pcm-events.txt"
        || (name.ends_with(".txt") && (name.starts_with("dump-") || name.starts_with("ui-")))
}

pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn of(root: &Path) -> Store {
        Store { root: root.to_path_buf() }
    }

    pub fn case_dir(&self, id: &str) -> PathBuf {
        self.root.join("scenarios").join(id)
    }

    /// The stored key.toml of a case: (top-level pairs, files).
    pub fn stored(
        &self,
        id: &str,
    ) -> Option<(std::collections::BTreeMap<String, String>, std::collections::BTreeMap<String, String>)> {
        let text = std::fs::read_to_string(self.case_dir(id).join(KEY_FILE)).ok()?;
        Some(lite::parse(&text))
    }

    pub fn status(&self, now: &Key) -> Status {
        let Some((top, files)) = self.stored(&now.id) else {
            // A directory with result files and no key.toml is an import that lost it: treat as missing.
            return Status::Missing;
        };
        if top.get("imported").is_some_and(|v| v == "true") || top.get("key").is_none_or(std::string::String::is_empty)
        {
            return Status::Imported;
        }
        if top.get("key") == Some(&now.key) {
            return Status::Fresh;
        }
        let mut why = Vec::new();
        if top.get("script").is_some_and(|s| *s != now.script) {
            why.push("the script moved".to_string());
        }
        if top.get("args").is_some_and(|a| *a != now.args) {
            why.push("its arguments changed".to_string());
        }
        if top.get("dylib_sha256").is_some_and(|d| *d != now.dylib) {
            why.push("the dylib source changed".to_string());
        }
        for (p, h) in &now.files {
            match files.get(p) {
                None => why.push(format!("{p} is newly loaded")),
                Some(old) if old != h => why.push(format!("{p} changed")),
                _ => {}
            }
        }
        for p in files.keys().filter(|p| !now.files.contains_key(*p)) {
            why.push(format!("{p} is no longer loaded"));
        }
        if why.is_empty() {
            why.push("the key changed".to_string());
        }
        Status::Stale(why)
    }

    /// The binary hash `PROVENANCE` names, against the installed game's, when they differ.
    pub fn binary_mismatch(&self, _env: &Env) -> Option<String> {
        let text = std::fs::read_to_string(self.root.join(PROVENANCE)).ok()?;
        let recorded = text.lines().find_map(|l| l.strip_prefix("binary "))?.trim().to_string();
        let bin = key::original_binary()?;
        let now = key::file_sha(&bin)?;
        (now != recorded).then(|| format!("the game binary is not the recorded one (PROVENANCE {recorded}, installed {now}): every recording is suspect"))
    }
}

// ------------------------------------------------------------------------------------ normalise

/// The machine-specific prefixes of one run.
pub struct Places<'a> {
    /// The run's output directory (`--out` of run.py).
    pub out: Option<&'a str>,
    pub repo: Option<&'a str>,
}

/// Replaces the run's output directory with `<out>`, the repository with `<repo>`, and the original's
/// temporary user directory (`.../av-e2e-XXXXXX[/...]`, run.py's mkdtemp) with `<user>`. tools/sc4record.py
/// does the same to the files it stores; the comparator puts the port's paths through this too.
pub fn normalise(text: &str, places: &Places<'_>) -> String {
    let mut s = text.to_string();
    for (p, ph) in [(places.out, OUT), (places.repo, REPO)] {
        if let Some(p) = p.map(|p| p.trim_end_matches('/')).filter(|p| !p.is_empty()) {
            s = s.replace(p, ph);
        }
    }
    // `<anything without space or quote>/av-e2e-<id>` -> `<user>`
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find("av-e2e-") {
        let tail = &rest[i + 7..];
        let id_len = tail.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(tail.len());
        let is_dir_name = id_len > 0 && rest[..i].ends_with('/');
        if !is_dir_name {
            out.push_str(&rest[..i + 7]);
            rest = tail;
            continue;
        }
        // Back to the start of the path token.
        let head = &rest[..i];
        let start = head.rfind(|c: char| c.is_whitespace() || c == '"' || c == '\'').map_or(0, |p| p + 1);
        out.push_str(&head[..start]);
        out.push_str(USER);
        rest = &tail[id_len..];
    }
    out.push_str(rest);
    out
}

/// A case id as a file name (ids are already safe; kept for the queue's file names).
pub fn file_name(case: &str) -> String {
    case.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

// -------------------------------------------------------------------------------------- outside

/// One row of `outside-git.tsv`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Art {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

pub fn parse_outside(text: &str) -> Vec<Art> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some(Art { path: f.next()?.to_string(), sha256: f.next()?.to_string(), size: f.next()?.parse().ok()? })
        })
        .collect()
}

pub fn outside_text(rows: &[Art]) -> String {
    let mut rows = rows.to_vec();
    rows.sort();
    use std::fmt::Write as _;
    let mut t = String::from("path\tsha256\tsize\n");
    for r in rows {
        let _ = writeln!(t, "{}\t{}\t{}", r.path, r.sha256, r.size);
    }
    t
}
