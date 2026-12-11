//! The on-disk cache of compiled modules: a second load is a hit, and every entry the cache did not write itself for
//! this exact module and engine (corrupted, truncated, planted, copied from another install, symlinked, half
//! written) is refused before a byte of it runs, then compiled and written again.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use avenue_mod_api::{
    CellXZ, Command, Date, Holder, Hook, JobId, JobKind, Money, SettingValue, SimHost, SimView, ZoneType,
};

use super::aot::{
    AotCache, CacheOutcome, HEADER_BYTES, RejectReason, cached_loads, entry_key, hmac_sha256, jit_compiles,
    stop_before_rename,
};
use super::{Engine, Lend, Precompiler, WasmInstance};
use crate::paths::ModPaths;
use crate::runtime::limits::Timing;

/// A host that answers every question with nothing and ignores what the guest does.
struct Quiet;

impl SimView for Quiet {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money::default()
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (0, 0)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn setting(&self, _key: &str) -> Option<SettingValue> {
        None
    }
    fn attachment(&self, _holder: Holder, _name: &str) -> Option<Vec<u8>> {
        None
    }
}

impl SimHost for Quiet {
    fn command(&mut self, _c: Command) {}
    fn rand(&mut self) -> u32 {
        0
    }
    fn log(&mut self, _line: &str) {}
    fn spawn_job(&mut self, _kind: JobKind, _input: &[u8], _join_after_ticks: u32) -> JobId {
        JobId(0)
    }
}

fn fixture(name: &str) -> Vec<u8> {
    wat::parse_file(format!("tests/fixtures/{name}.wat")).expect("the fixture is valid text format")
}

/// A raw wasmtime engine with the game's settings for `timing`.
fn raw(timing: Timing) -> wasmtime::Engine {
    wasmtime::Engine::new(&Engine::config(timing)).expect("the engine is made")
}

fn open(dir: &Path) -> AotCache {
    AotCache::open(dir.to_path_buf()).expect("the cache folder is usable")
}

/// Loads `wasm` through `cache` with a play engine, and checks the module runs: the echo guest answers `OK!`.
fn load(cache: &AotCache, wasm: &[u8]) -> CacheOutcome {
    let engine = Engine::with_aot(Timing::Play, Some(cache.clone())).expect("the engine is made");
    let (module, outcome) = engine.compile_cached(wasm).expect("the module loads");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let answer = instance.call(Hook::Month, &[], Lend::Sim(&mut Quiet)).expect("the call finishes");
    assert_eq!(answer.bytes, b"OK!");
    outcome.expect("a play engine with a cache reads it")
}

/// The one entry file of the cache under `root`.
fn the_entry(root: &Path) -> PathBuf {
    let entries = entries(root);
    assert_eq!(entries.len(), 1, "{entries:?}");
    entries.into_iter().next().expect("one entry")
}

/// Every `.cwasm` file under `root`, at any depth.
fn entries(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(read) = std::fs::read_dir(&folder) else { continue };
        for entry in read.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "cwasm") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Behaviour: HMAC-SHA256 gives the RFC 4231 answers, for a short key and for one longer than a block.
/// Why: the cache's MAC is hand-written on `sha2`, so it is pinned to the standard's vectors.
#[test]
fn hmac_matches_rfc4231() {
    let hex = |bytes: [u8; 32]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    assert_eq!(
        hex(hmac_sha256(b"Jefe", &[b"what do ya ", b"want for nothing?"])),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        hex(hmac_sha256(&[0xaa; 131], &[b"Test Using Larger Than Block-Size Key - Hash Key First"])),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

/// Behaviour: the first load compiles and stores the module, the second reads it back without compiling; both run.
/// Why: compiling a mod's code is the slow part of starting it, and the code does not change between two starts.
#[test]
fn a_second_load_is_a_cache_hit() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let wasm = fixture("echo");
    assert_eq!(load(&cache, &wasm), CacheOutcome::Miss { stored: true });
    let compiled = jit_compiles();
    let read = cached_loads();
    assert_eq!(load(&cache, &wasm), CacheOutcome::Hit);
    assert_eq!(jit_compiles(), compiled, "a hit compiles nothing");
    assert_eq!(cached_loads(), read + 1);
}

/// Behaviour: the entry key binds the module's bytes and the engine's compile settings: a play and a deterministic
/// engine, or two modules, never share an entry, while two engines with the same settings do.
/// Why: compiled code is only valid for the exact module and settings it was compiled from.
#[test]
fn the_key_changes_with_the_engine_config() {
    let (echo, spin) = (fixture("echo"), fixture("spin"));
    let play = raw(Timing::Play);
    assert_ne!(entry_key(&play, &echo), entry_key(&raw(Timing::Deterministic), &echo));
    assert_ne!(entry_key(&play, &echo), entry_key(&play, &spin));
    assert_eq!(entry_key(&play, &echo), entry_key(&raw(Timing::Play), &echo));
}

/// Behaviour: one flipped byte in an entry's code is refused (bad MAC), the module is compiled again and works, and
/// the entry is written again (the next load is a hit). Why: deserialized bytes run as machine code; bit rot must
/// never reach the CPU.
#[test]
fn a_corrupted_entry_is_recompiled() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let wasm = fixture("echo");
    load(&cache, &wasm);
    let path = the_entry(dir.path());
    let mut bytes = std::fs::read(&path).expect("readable");
    let last = bytes.len() - 1;
    bytes[HEADER_BYTES + (last - HEADER_BYTES) / 2] ^= 0x40;
    std::fs::write(&path, &bytes).expect("writable");
    let read = cached_loads();
    assert_eq!(load(&cache, &wasm), CacheOutcome::Rejected { reason: RejectReason::BadMac, stored: true });
    assert_eq!(cached_loads(), read, "the corrupted code was never deserialized");
    assert_eq!(load(&cache, &wasm), CacheOutcome::Hit);
}

/// Behaviour: an entry cut short (a crash, a full disk) is refused as truncated and replaced.
/// Why: a short file must never be read past its end or deserialized.
#[test]
fn a_truncated_entry_is_recompiled() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let wasm = fixture("echo");
    load(&cache, &wasm);
    let path = the_entry(dir.path());
    let bytes = std::fs::read(&path).expect("readable");
    std::fs::write(&path, &bytes[..40]).expect("writable");
    assert_eq!(load(&cache, &wasm), CacheOutcome::Rejected { reason: RejectReason::Truncated, stored: true });
    // Whole header, payload cut: also truncated.
    std::fs::write(&path, &bytes[..bytes.len() - 1]).expect("writable");
    assert_eq!(load(&cache, &wasm), CacheOutcome::Rejected { reason: RejectReason::Truncated, stored: true });
    assert_eq!(load(&cache, &wasm), CacheOutcome::Hit);
}

/// Behaviour: a valid entry copied from another install (another `install.key`) is refused.
/// Why: a synced or copied profile must not carry code compiled elsewhere, possibly for another CPU.
#[test]
fn an_entry_from_another_install_is_rejected() {
    let (here, there) = (tempfile::tempdir().expect("a temp folder"), tempfile::tempdir().expect("a temp folder"));
    let (ours, theirs) = (open(here.path()), open(there.path()));
    let wasm = fixture("echo");
    load(&theirs, &wasm);
    let foreign = the_entry(there.path());
    let relative = foreign.strip_prefix(there.path()).expect("under the cache");
    let planted = here.path().join(relative);
    std::fs::create_dir_all(planted.parent().expect("a folder")).expect("the folder is made");
    std::fs::copy(&foreign, &planted).expect("copied");
    let read = cached_loads();
    assert_eq!(load(&ours, &wasm), CacheOutcome::Rejected { reason: RejectReason::BadMac, stored: true });
    assert_eq!(cached_loads(), read);
}

/// Behaviour: a file with the right magic, format, key and length around real compiled code, signed with any key but
/// this install's, is refused before deserialization. Why: the MAC under the per-install key is what proves the
/// cache itself wrote the file; anything else dropped into the folder is arbitrary code.
#[test]
fn a_planted_payload_with_a_valid_header_is_rejected() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let wasm = fixture("echo");
    load(&cache, &wasm);
    let path = the_entry(dir.path());
    let engine = raw(Timing::Play);
    let payload = engine.precompile_module(&wasm).expect("compiles");
    let key = entry_key(&engine, &wasm);
    let mut header = Vec::with_capacity(HEADER_BYTES);
    header.extend_from_slice(&std::fs::read(&path).expect("readable")[..12]);
    header.extend_from_slice(&key);
    header.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    let mac = hmac_sha256(&[0; 32], &[&header, &payload]);
    header.extend_from_slice(&mac);
    std::fs::write(&path, [header, payload].concat()).expect("planted");
    let read = cached_loads();
    assert_eq!(load(&cache, &wasm), CacheOutcome::Rejected { reason: RejectReason::BadMac, stored: true });
    assert_eq!(cached_loads(), read, "the planted code was never deserialized");
}

/// Behaviour: an entry that is a symlink is refused even when the file it points to is a valid entry, and a regular
/// entry takes its place. Why: a link could make the cache read (and trust) a file outside its folder.
#[cfg(unix)]
#[test]
fn a_symlinked_entry_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let wasm = fixture("echo");
    load(&cache, &wasm);
    let path = the_entry(dir.path());
    let aside = dir.path().join("aside.bin");
    std::fs::rename(&path, &aside).expect("moved");
    std::os::unix::fs::symlink(&aside, &path).expect("linked");
    let read = cached_loads();
    assert_eq!(load(&cache, &wasm), CacheOutcome::Rejected { reason: RejectReason::NotAFile, stored: true });
    assert_eq!(cached_loads(), read);
    assert!(std::fs::symlink_metadata(&path).expect("there").file_type().is_file());
    assert_eq!(load(&cache, &wasm), CacheOutcome::Hit);
}

/// Behaviour: a write stopped between the flush and the rename leaves no entry under the final name (the module
/// still loads, unstored), and the next load is a plain miss. Why: a reader must never see a half-written entry.
#[test]
fn writes_are_atomic() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let wasm = fixture("echo");
    stop_before_rename(true);
    let outcome = load(&cache, &wasm);
    stop_before_rename(false);
    assert_eq!(outcome, CacheOutcome::Miss { stored: false });
    assert!(entries(dir.path()).is_empty(), "no entry under its final name");
    assert_eq!(load(&cache, &wasm), CacheOutcome::Miss { stored: true });
    assert_eq!(load(&cache, &wasm), CacheOutcome::Hit);
}

/// Behaviour: a deterministic engine given a cache neither reads nor writes it. Why: every live-only optimisation
/// is off in a deterministic run, which compiles exactly as it always did.
#[test]
fn the_cache_is_off_in_deterministic_runs() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let engine = Engine::with_aot(Timing::Deterministic, Some(open(dir.path()))).expect("the engine is made");
    let (_module, outcome) = engine.compile_cached(&fixture("echo")).expect("compiles");
    assert_eq!(outcome, None);
    assert!(entries(dir.path()).is_empty());
}

/// Behaviour: storing an entry removes the folders of other engine settings (an older wasmtime, other CPU flags)
/// and their entries, and leaves alone anything the cache did not make. Why: entries no engine of this build can
/// load are dead weight, but the folder may be one the player chose.
#[test]
fn sweep_removes_other_compat_dirs() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let stale = dir.path().join("0123456789abcdef");
    std::fs::create_dir_all(&stale).expect("the folder is made");
    std::fs::write(stale.join(format!("{}.cwasm", "ab".repeat(32))), b"old").expect("written");
    let notes = dir.path().join("notes");
    std::fs::create_dir_all(&notes).expect("the folder is made");
    std::fs::write(notes.join("keep.txt"), b"mine").expect("written");
    load(&cache, &fixture("echo"));
    assert!(!stale.exists(), "the other settings' folder is gone");
    assert!(notes.join("keep.txt").exists(), "a folder the cache did not make stays");
    assert_eq!(entries(dir.path()).len(), 1, "the current entry stays");
}

/// Behaviour: past its byte limit the cache drops its oldest entries first. Why: the cache must not grow without end
/// as mods are updated.
#[test]
fn sweep_keeps_the_cache_under_its_size() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cache = open(dir.path());
    let engine = raw(Timing::Play);
    let modules = [fixture("echo"), fixture("spin"), fixture("grow")];
    for wasm in &modules {
        cache.precompile(&engine, wasm).expect("compiles");
    }
    let mut stored = entries(dir.path());
    assert_eq!(stored.len(), 3);
    // The first one is the oldest, the last the newest.
    let now = SystemTime::now();
    for (age, path) in (0..3u64).rev().zip(&stored) {
        let file = std::fs::File::options().write(true).open(path).expect("opens");
        file.set_modified(now - Duration::from_secs(60 * (age + 1))).expect("dated");
    }
    let sizes: Vec<u64> = stored.iter().map(|path| std::fs::metadata(path).expect("there").len()).collect();
    let oldest = stored.remove(0);
    cache.sweep_to(&engine, sizes[1] + sizes[2]);
    assert!(!oldest.exists(), "the oldest entry went first");
    assert_eq!(entries(dir.path()), stored, "the two newest fit");
}

/// Behaviour: code compiled ahead by a [`Precompiler`] on another thread is a hit for the game's play engine, which
/// then compiles nothing; precompiling it again does nothing. Why: a live reload compiles off the game thread, and
/// the game thread only loads the result.
#[test]
fn a_precompiled_entry_is_a_hit_for_the_game_engine() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let wasm = fixture("echo");
    let ahead = Precompiler::new(open(dir.path())).expect("the precompiler is made");
    let worker = std::thread::spawn({
        let wasm = wasm.clone();
        move || (ahead.precompile(&wasm), ahead.precompile(&wasm))
    });
    let (first, second) = worker.join().expect("the worker ends");
    assert_eq!(first.expect("compiles"), CacheOutcome::Miss { stored: true });
    assert_eq!(second.expect("compiles"), CacheOutcome::Hit);
    let compiled = jit_compiles();
    assert_eq!(load(&open(dir.path()), &wasm), CacheOutcome::Hit);
    assert_eq!(jit_compiles(), compiled, "the game thread compiled nothing");
}

/// Behaviour: the install key is made once (32 bytes, readable by its owner only) and read back unchanged; a key
/// file of the wrong size is replaced. Why: the key signs every entry, so it must stay the same between runs and be
/// private to the player.
#[test]
fn the_install_key_is_made_once_and_kept() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let first = open(dir.path());
    let key_file = dir.path().join("install.key");
    let key = std::fs::read(&key_file).expect("written");
    assert_eq!(key.len(), 32);
    assert_ne!(key, [0; 32]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&key_file).expect("there").permissions().mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    let wasm = fixture("echo");
    load(&first, &wasm);
    assert_eq!(load(&open(dir.path()), &wasm), CacheOutcome::Hit, "a reopened cache verifies its own entries");
    assert_eq!(std::fs::read(&key_file).expect("kept"), key);
    std::fs::write(&key_file, b"short").expect("written");
    let replaced = open(dir.path());
    assert_eq!(std::fs::read(&key_file).expect("replaced").len(), 32);
    assert_eq!(load(&replaced, &wasm), CacheOutcome::Rejected { reason: RejectReason::BadMac, stored: true });
}

/// Behaviour: the cache sits in `ModCache/wasm-aot` beside the settings folder, outside the mods folder; an
/// environment variable moves it, another turns it off. Why: a mod package is unpacked under the settings and mods
/// folders, so it can never drop an entry where the cache reads.
#[test]
fn the_cache_folder_follows_the_settings_folder() {
    let root = PathBuf::from("/profile");
    let paths = ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") };
    assert_eq!(AotCache::resolve_dir(&paths, None, None), Some(root.join("ModCache").join("wasm-aot")));
    assert_eq!(
        AotCache::resolve_dir(&paths, Some("".into()), Some("".into())),
        Some(root.join("ModCache").join("wasm-aot"))
    );
    assert_eq!(AotCache::resolve_dir(&paths, None, Some("/elsewhere".into())), Some(PathBuf::from("/elsewhere")));
    for off in ["off", "0", "OFF", "false"] {
        assert_eq!(AotCache::resolve_dir(&paths, Some(off.into()), Some("/elsewhere".into())), None, "{off}");
    }
    assert!(AotCache::resolve_dir(&paths, Some("on".into()), None).is_some());
}

/// Measures a cold compile against a warm cache load, for the echo fixture and the compiled Monthly Report guest
/// (`examples/mods/monthly_report`, wasm32-unknown-unknown) when it is built. Prints the times; the only check is
/// that a hit is faster than compiling the real guest.
#[test]
fn cold_jit_against_warm_cache_load() {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|value| !value.is_empty())
        .map_or_else(|| Path::new("../../target").to_path_buf(), PathBuf::from);
    let guest = ["release", "debug"]
        .iter()
        .map(|profile| target.join(format!("wasm32-unknown-unknown/{profile}/monthly_report.wasm")))
        .find(|path| path.exists());
    let mut samples = vec![("echo.wat".to_owned(), fixture("echo"))];
    match &guest {
        Some(path) => samples.push((path.display().to_string(), std::fs::read(path).expect("readable"))),
        None => eprintln!("monthly_report is not built for wasm32-unknown-unknown: only the fixture is measured"),
    }
    for (name, wasm) in samples {
        let dir = tempfile::tempdir().expect("a temp folder");
        let cache = open(dir.path());
        let engine = Engine::with_aot(Timing::Play, Some(cache)).expect("the engine is made");
        let jit = Engine::new(Timing::Play).expect("the engine is made");
        let started = Instant::now();
        jit.compile(&wasm).expect("compiles");
        let cold = started.elapsed();
        let started = Instant::now();
        let (_module, miss) = engine.compile_cached(&wasm).expect("compiles");
        let store = started.elapsed();
        let started = Instant::now();
        let (_module, hit) = engine.compile_cached(&wasm).expect("loads");
        let warm = started.elapsed();
        assert_eq!((miss, hit), (Some(CacheOutcome::Miss { stored: true }), Some(CacheOutcome::Hit)));
        eprintln!(
            "{name} ({} bytes): cold JIT {cold:?}, miss (compile + store) {store:?}, warm cache load {warm:?}",
            wasm.len()
        );
        if guest.as_ref().is_some_and(|path| path.display().to_string() == name) {
            assert!(warm < cold, "a hit ({warm:?}) is faster than compiling ({cold:?})");
        }
    }
}
