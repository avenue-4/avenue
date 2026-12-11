//! Every scenario script compiles with the embedded Lua 5.0 (no game, no run).

use std::ffi::CString;
use std::path::{Path, PathBuf};

/// Compiles `src` with Lua 5.0 without running it; the error text on a syntax error.
fn compile(name: &str, src: &[u8]) -> Result<(), String> {
    let chunk = CString::new(name).expect("a name without NUL");
    // SAFETY: a private state, used on this thread only and closed before returning; the buffer
    // and the chunk name outlive the call.
    unsafe {
        let l = lua50_sys::lua_open();
        assert!(!l.is_null(), "lua_open failed");
        let rc = lua50_sys::luaL_loadbuffer(l, src.as_ptr().cast(), src.len(), chunk.as_ptr());
        let res = if rc == 0 {
            Ok(())
        } else {
            let p = lua50_sys::lua_tostring(l, -1);
            Err(if p.is_null() {
                format!("load error {rc}")
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            })
        };
        lua50_sys::lua_close(l);
        res
    }
}

fn lua_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).expect("scenario dir").map(|e| e.unwrap().path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            lua_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "lua") {
            out.push(p);
        }
    }
}

/// Behaviour: the checker accepts Lua 5.0 code and rejects syntax that only Lua 5.1 has.
/// Why: without a negative check the scan below could pass while compiling nothing meaningful.
#[test]
fn the_checker_rejects_lua_51_syntax() {
    assert_eq!(compile("ok", b"local t = {} local n = table.getn(t)"), Ok(()));
    assert!(compile("len", b"local t = {} local n = #t").is_err(), "the # operator is Lua 5.1");
    assert!(compile("hex", b"local x = 0x10").is_err(), "hex literals are Lua 5.1");
}

/// Behaviour: every `scenarios/**/*.lua` compiles with the embedded Lua 5.0.
/// Why: a scenario with a 5.1-only construct fails only when the game runs it, which needs game data.
#[test]
fn every_scenario_compiles_with_lua_50() {
    // Relative to the package directory, the working directory under cargo test.
    let root = PathBuf::from("../../scenarios");
    let mut files = Vec::new();
    lua_files(&root, &mut files);
    assert!(files.len() > 300, "only {} scenario files found under {}", files.len(), root.display());
    let mut bad = Vec::new();
    for f in &files {
        let src = std::fs::read(f).expect("readable scenario");
        let rel = f.strip_prefix(&root).unwrap().to_string_lossy().into_owned();
        if let Err(e) = compile(&rel, &src) {
            bad.push(format!("{rel}: {e}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} of {} scenarios do not compile with Lua 5.0:\n{}",
        bad.len(),
        files.len(),
        bad.join("\n")
    );
}
