//! The wire between the engine and a session host: one JSON object a line each way over a local socket (a Unix
//! socket file, a named pipe on Windows), answered in order. A request is `{"op": "...", "args": [...]}`; an answer
//! is `{"ok": true, "value": ...}` or `{"ok": false, "error": "..."}`.
//!
//! Also where sessions live on disk: the state folder (`$SC4QA_STATE`, else `<temp>/av-qa`) holds one record per
//! running session or live game (`session/<name>.json`, `live/<name>.json`) and its work folder (`session/<name>/`:
//! logs, saves, shots). The Unix sockets live under `/tmp` (see `socket_name`).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use interprocess::local_socket::Stream;
use interprocess::local_socket::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One request to a session host.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub op: String,
    #[serde(default)]
    pub args: Vec<Value>,
}

/// One answer of a session host.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Answer {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Answer {
    pub fn value(v: Value) -> Answer {
        Answer { ok: true, value: Some(v), error: None }
    }

    pub fn error(e: impl Into<String>) -> Answer {
        Answer { ok: false, value: None, error: Some(e.into()) }
    }

    /// The value, or the error as `Err`.
    pub fn into_result(self) -> Result<Value, String> {
        if self.ok { Ok(self.value.unwrap_or(Value::Null)) } else { Err(self.error.unwrap_or_else(|| "failed".into())) }
    }
}

/// What a session or live record on disk says about its process.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Record {
    pub name: String,
    /// "session" (a headless game host) or "live" (a hidden avenue).
    pub kind: String,
    pub pid: u32,
    /// The socket's path (Unix) or pipe name (Windows).
    pub socket: String,
    /// The binary the process runs.
    pub binary: String,
    pub log: String,
    /// Seconds since the Unix epoch when it started.
    pub started: u64,
}

/// The root of the tool's files: `$SC4QA_STATE`, else `<temp>/av-qa`.
pub fn state_dir() -> PathBuf {
    std::env::var_os("SC4QA_STATE")
        .filter(|v| !v.is_empty())
        .map_or_else(|| std::env::temp_dir().join("av-qa"), PathBuf::from)
}

/// A session or live game name: 1 to 40 letters, digits, `-` or `_` (it names files and sockets).
pub fn check_name(name: &str) -> Result<(), String> {
    let ok =
        !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok { Ok(()) } else { Err(format!("bad name {name:?}: use 1-40 letters, digits, '-' or '_'")) }
}

/// The folder of one session's or live game's files (`kind` is "session" or "live").
pub fn work_dir(state: &Path, kind: &str, name: &str) -> PathBuf {
    state.join(kind).join(name)
}

/// The record file of a session or live game.
pub fn record_path(state: &Path, kind: &str, name: &str) -> PathBuf {
    state.join(kind).join(format!("{name}.json"))
}

/// The socket a session host listens on: on Unix a file under `/tmp` (a socket path must stay under about 100
/// bytes, and the temp folder of macOS is long), in a folder named after the state folder so two state folders never
/// share sockets; a named pipe on Windows.
pub fn socket_name(state: &Path, kind: &str, name: &str) -> String {
    let tag = fnv(state.to_string_lossy().as_bytes());
    if cfg!(windows) {
        format!("av-qa-{tag:08x}-{kind}-{name}")
    } else {
        let base = if Path::new("/tmp").is_dir() { PathBuf::from("/tmp") } else { std::env::temp_dir() };
        base.join(format!("av-qa-{tag:08x}")).join(format!("{kind}-{name}.sock")).to_string_lossy().into_owned()
    }
}

/// The first free `<dir>/<stem>-<n>.<ext>`, counting from 1.
pub fn numbered(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let at = |n: u32| dir.join(format!("{stem}-{n}.{ext}"));
    (1..u32::MAX).map(at).find(|p| !p.exists()).unwrap_or_else(|| at(u32::MAX))
}

/// A short stable hash (FNV-1a, 32 bits).
fn fnv(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(*b)).wrapping_mul(0x0100_0193))
}

/// Connects to a session host's socket.
pub fn connect(socket: &str) -> std::io::Result<Stream> {
    #[cfg(windows)]
    {
        use interprocess::local_socket::GenericNamespaced;
        Stream::connect(socket.to_ns_name::<GenericNamespaced>()?)
    }
    #[cfg(not(windows))]
    {
        use interprocess::local_socket::GenericFilePath;
        Stream::connect(socket.to_fs_name::<GenericFilePath>()?)
    }
}

/// Creates the listener of a session host's socket (a stale socket file of a dead host is replaced).
pub fn listen(socket: &str) -> std::io::Result<interprocess::local_socket::Listener> {
    use interprocess::local_socket::ListenerOptions;
    #[cfg(windows)]
    let name = {
        use interprocess::local_socket::GenericNamespaced;
        socket.to_ns_name::<GenericNamespaced>()?
    };
    #[cfg(not(windows))]
    let name = {
        use interprocess::local_socket::GenericFilePath;
        if let Some(dir) = Path::new(socket).parent() {
            std::fs::create_dir_all(dir)?;
        }
        // A socket file someone still answers on belongs to a running host: never take it over.
        if connect(socket).is_ok() {
            return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another process listens on it"));
        }
        let _ = std::fs::remove_file(socket);
        socket.to_fs_name::<GenericFilePath>()?
    };
    ListenerOptions::new().name(name).create_sync()
}

/// A connection that sends one line and reads one line back.
pub struct Conn {
    reader: BufReader<Stream>,
}

impl Conn {
    pub fn open(socket: &str) -> std::io::Result<Conn> {
        Ok(Conn { reader: BufReader::new(connect(socket)?) })
    }

    /// Sends one JSON line and waits for the one answer line.
    pub fn call_line(&mut self, line: &str) -> Result<String, String> {
        let stream = self.reader.get_mut();
        stream
            .write_all(line.as_bytes())
            .and_then(|()| stream.write_all(b"\n"))
            .and_then(|()| stream.flush())
            .map_err(|e| format!("the connection broke: {e}"))?;
        let mut answer = String::new();
        let n = self.reader.read_line(&mut answer).map_err(|e| format!("the connection broke: {e}"))?;
        if n == 0 {
            return Err("the process closed the connection (it ended: see its log)".into());
        }
        Ok(answer)
    }

    /// One request to a session host.
    pub fn call(&mut self, op: &str, args: Vec<Value>) -> Result<Value, String> {
        let line = serde_json::to_string(&Request { op: op.to_string(), args }).map_err(|e| e.to_string())?;
        let answer = self.call_line(&line)?;
        let answer: Answer =
            serde_json::from_str(answer.trim()).map_err(|e| format!("a bad answer ({e}): {answer}"))?;
        answer.into_result()
    }
}

/// Whether process `pid` still runs.
pub fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else { return false };
        // SAFETY: kill with signal 0 only checks that the process exists.
        (unsafe { libc::kill(pid, 0) }) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        // Without kill(2) the socket decides: a record whose socket does not answer is stale.
        pid != 0
    }
}

/// Ends process `pid` (one this tool started).
pub fn kill(pid: u32) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(pid) {
            // SAFETY: a signal to a process this tool started.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]).output();
    }
}

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: a name that would make a bad file or socket name is refused. Why: port-only tooling; a session
    /// name becomes part of paths.
    #[test]
    fn names_are_checked() {
        assert!(check_name("traffic-1_b").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("../x").is_err());
        assert!(check_name(&"a".repeat(41)).is_err());
    }

    /// Behaviour: an answer turns into the value or the error. Why: port-only tooling; the wire format.
    #[test]
    fn answers_round_trip() {
        let a: Answer = serde_json::from_str(r#"{"ok":true,"value":3}"#).unwrap();
        assert_eq!(a.into_result(), Ok(Value::from(3)));
        let e: Answer = serde_json::from_str(r#"{"ok":false,"error":"no city"}"#).unwrap();
        assert_eq!(e.into_result(), Err("no city".to_string()));
    }
}
