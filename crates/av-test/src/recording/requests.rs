//! The queue of cases to record: one `<case>.toml` per case in `target/recording-requests/`, written by
//! `--list-recordings` for a case whose recording is missing or stale, taken away when the case is
//! recorded. tools/sc4record.py reads the queue (it parses the same flat TOML subset, `lite`).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use super::key::Key;
use super::lite;
use super::store::file_name;
use crate::runner::Item;

/// One case to record. `key` and `files` are what the recording will be stamped with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub key: Key,
    /// The scenario file's absolute path (the recorder runs it).
    pub script_abs: String,
    pub wallclock: bool,
    /// `missing`, `stale: ...` or `requested`.
    pub reason: String,
}

impl Request {
    pub fn new(key: &Key, item: &Item, reason: &str) -> Request {
        Request {
            key: key.clone(),
            script_abs: item.path.display().to_string(),
            wallclock: item.wallclock,
            reason: reason.to_string(),
        }
    }

    /// The text of the request file. Its fields are also what the recorder copies into `key.toml`.
    pub fn to_text(&self) -> String {
        let k = &self.key;
        let top = [
            ("case", k.id.clone()),
            ("name", k.name.clone()),
            ("script", k.script.clone()),
            ("script_abs", self.script_abs.clone()),
            ("args", k.args.clone()),
            ("reason", self.reason.clone()),
            ("key", k.key.clone()),
            ("dylib_sha256", k.dylib.clone()),
        ];
        lite::write(&top, &k.files)
    }

    pub fn from_text(text: &str) -> Option<Request> {
        let (top, files) = lite::parse(text);
        let get = |n: &str| top.get(n).cloned();
        Some(Request {
            key: Key {
                id: get("case")?,
                name: get("name").unwrap_or_default(),
                script: get("script")?,
                args: get("args").unwrap_or_default(),
                key: get("key")?,
                dylib: get("dylib_sha256").unwrap_or_default(),
                files: files.into_iter().collect::<BTreeMap<_, _>>(),
            },
            script_abs: get("script_abs")?,
            wallclock: false,
            reason: get("reason").unwrap_or_default(),
        })
    }
}

/// The queue's directory: `recording-requests` of the target directory.
pub fn directory(repo: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| repo.join("target"), PathBuf::from).join("recording-requests")
}

fn path(queue: &Path, case: &str) -> PathBuf {
    queue.join(format!("{}.toml", file_name(case)))
}

/// Queues a case, in place of an earlier request for it.
pub fn write(queue: &Path, request: &Request) -> io::Result<()> {
    std::fs::create_dir_all(queue)?;
    std::fs::write(path(queue, &request.key.id), request.to_text())
}

/// The queued cases, by case id. A file that does not parse is left alone.
pub fn pending(queue: &Path) -> Vec<Request> {
    let Ok(entries) = std::fs::read_dir(queue) else { return Vec::new() };
    let mut requests: Vec<Request> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".toml"))
        .filter_map(|e| Request::from_text(&std::fs::read_to_string(e.path()).ok()?))
        .collect();
    requests.sort_by(|a, b| a.key.id.cmp(&b.key.id));
    requests
}

/// Takes a case out of the queue.
pub fn remove(queue: &Path, case: &str) {
    let _ = std::fs::remove_file(path(queue, case));
}
