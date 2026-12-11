//! The key of a recording: the sha256 of everything the recording depends on (module doc of
//! [`super`]). A recording whose key differs from the current one is stale.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::runner::Item;

/// The game executable the recordings are made from; the `AVENUE_ORIGINAL_BIN` environment variable overrides it.
pub fn original_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AVENUE_ORIGINAL_BIN") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(
        "Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/MacOS/Sim City 4 Deluxe Editionsub",
    ))
}

/// What a key is made from, besides the item: hashed once per run.
pub struct Env {
    pub repo: PathBuf,
    /// Hash of the dylib's source: every `.c` and `.h` file in the e2e harness, by name.
    pub dylib: String,
    cache: RefCell<HashMap<PathBuf, String>>,
}

impl Env {
    pub fn new(repo: &Path) -> Env {
        // The e2e harness sources are not part of the repository, so this hash is constant.
        Env { repo: repo.to_path_buf(), dylib: sha256_hex(b""), cache: RefCell::new(HashMap::new()) }
    }

    fn sha(&self, path: &Path) -> String {
        if let Some(s) = self.cache.borrow().get(path) {
            return s.clone();
        }
        let s = file_sha(path).unwrap_or_else(|| MISSING.into());
        self.cache.borrow_mut().insert(path.to_path_buf(), s.clone());
        s
    }
}

/// The hash written for a file that does not exist.
pub const MISSING: &str = "missing";

/// sha256 of a file; None when it cannot be read.
pub fn file_sha(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| sha256_hex(&b))
}

/// What one recording was made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// Directory name under `recordings/scenarios/` ([`case_id`]).
    pub id: String,
    /// The case's name inside the script (a family case) or the file's relative path.
    pub name: String,
    /// The script, relative to the repository.
    pub script: String,
    pub args: String,
    /// The combined sha256: what `key.toml` stores as `key`.
    pub key: String,
    /// Hash of the dylib source.
    pub dylib: String,
    /// The script, the prelude, every library reached through `use()` and the fixture, by path relative to
    /// the repository, with their sha256.
    pub files: BTreeMap<String, String>,
}

/// The recording id of an item: the family case's name, else the file's path under its scenario directory
/// without `.lua`, `/` as `.`; every character outside `[A-Za-z0-9._-]` becomes `_`.
pub fn case_id(case: Option<&str>, rel: &str) -> String {
    let raw = match case {
        Some(c) => c.to_string(),
        None => rel.strip_suffix(".lua").unwrap_or(rel).replace('/', "."),
    };
    raw.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

/// The names `use("x")` loads in a script's source (comment lines skipped).
pub fn used_libraries(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in src.lines() {
        let code = line.split("--").next().unwrap_or("");
        let mut rest = code;
        while let Some(i) = rest.find("use(") {
            let before_ok =
                i == 0 || !rest[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            rest = &rest[i + 4..];
            if !before_ok {
                continue;
            }
            let t = rest.trim_start();
            let Some(q) = t.chars().next().filter(|c| *c == '"' || *c == '\'') else { continue };
            if let Some(end) = t[1..].find(q) {
                let name = &t[1..=end];
                if !name.is_empty() && !out.iter().any(|n| n == name) {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}

/// The fixture the argument line names (`fixture:<path>`, relative to the repository or to
/// `scenarios/fixtures/`), as the file paths to hash.
fn fixture_files(repo: &Path, args: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for tok in args.split_whitespace() {
        let Some(name) = tok.strip_prefix("fixture:") else { continue };
        let name = name.trim_matches(|c| c == '\'' || c == '"');
        for base in [repo.to_path_buf(), repo.join("scenarios/fixtures")] {
            let p = base.join(name);
            if p.is_dir() {
                let mut fs: Vec<PathBuf> = walk_files(&p);
                fs.sort();
                out.extend(fs);
                break;
            } else if p.exists() {
                out.push(p);
                break;
            }
        }
        if out.is_empty() {
            out.push(repo.join("scenarios/fixtures").join(name)); // hashes as `missing`
        }
    }
    out
}

fn walk_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk_files(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

fn relative(repo: &Path, p: &Path) -> String {
    p.strip_prefix(repo).unwrap_or(p).display().to_string()
}

/// The key of an item. The scenario directory is the item's path minus its `rel`; the prelude and libraries
/// are in `<scenario dir>/lua/`.
pub fn compute(env: &Env, item: &Item) -> Key {
    let path = item.path.to_string_lossy();
    let root = path.strip_suffix(item.rel.as_str()).map_or_else(|| env.repo.join("scenarios"), PathBuf::from);
    let lua = root.join("lua");
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let add = |p: &Path, files: &mut BTreeMap<String, String>| {
        files.insert(relative(&env.repo, p), env.sha(p));
    };
    add(&item.path, &mut files);
    add(&lua.join("prelude.lua"), &mut files);
    // Libraries, transitively (mayor.lua uses ui and ui_routes).
    let mut todo = vec![std::fs::read_to_string(&item.path).unwrap_or_default()];
    while let Some(src) = todo.pop() {
        for lib in used_libraries(&src) {
            let p = lua.join(format!("{lib}.lua"));
            if files.contains_key(&relative(&env.repo, &p)) {
                continue;
            }
            add(&p, &mut files);
            todo.push(std::fs::read_to_string(&p).unwrap_or_default());
        }
    }
    for f in fixture_files(&env.repo, &item.args) {
        add(&f, &mut files);
    }
    let name = item.case.clone().unwrap_or_else(|| item.rel.clone());
    let script = relative(&env.repo, &item.path);
    let key = combine(&script, &item.args, &files, &env.dylib);
    Key {
        id: case_id(item.case.as_deref(), &item.rel),
        name,
        script,
        args: item.args.clone(),
        key,
        dylib: env.dylib.clone(),
        files,
    }
}

/// The combined key: a text with one line per input, hashed.
pub fn combine(script: &str, args: &str, files: &BTreeMap<String, String>, dylib: &str) -> String {
    let mut t = format!("script {script}\nargs {args}\ndylib {dylib}\n");
    for (p, h) in files {
        let _ = writeln!(t, "file {p} {h}");
    }
    sha256_hex(t.as_bytes())
}

// ---------------------------------------------------------------------------------------- sha256

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
    0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
    0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
    0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];

/// FIPS 180-4 SHA-256 (the workspace has no hash crate; the recording keys need one stable digest).
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, c) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().fold(String::new(), |mut hex, x| {
        let _ = write!(hex, "{x:08x}");
        hex
    })
}
