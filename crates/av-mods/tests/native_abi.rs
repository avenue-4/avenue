//! The native index the launcher writes (`native_index_v1.toml`) and the loader that opens what it lists.
//!
//! The index tests write libraries of arbitrary bytes: only their hashes matter. The loader tests build a real
//! C-ABI library with the toolchain's own `rustc` and call into it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use av_mods::Timing;
use av_mods::bundled::sha256_hex;
use av_mods::native_abi::{
    DylibMod, EntryProblem, IndexEntry, IndexError, LoadError, NATIVE_INDEX_FILE, NativeCallError, NativeIndex,
    current_target_triple, load,
};

fn quoted(text: &str) -> String {
    toml::Value::String(text.to_owned()).to_string()
}

/// A good entry for the library at `dylib`, as the launcher writes it.
fn entry(id: &str, dylib: &Path) -> IndexEntry {
    IndexEntry {
        id: id.to_owned(),
        version: "0.1.0".to_owned(),
        source_sha256: "ab".repeat(32),
        dylib_sha256: sha256_hex(&fs::read(dylib).expect("the library is written")),
        dylib_path: dylib.to_string_lossy().into_owned(),
        api_line: "1.0".to_owned(),
        native_abi: 1,
        target_triple: current_target_triple().to_owned(),
    }
}

/// The index text the launcher writes for `entries`, with `format`.
fn index_text(format: u32, entries: &[IndexEntry]) -> String {
    let mut text = format!("format = {format}\n");
    for e in entries {
        text.push_str(&format!(
            "\n[[build]]\nid = {}\nversion = {}\nsource_sha256 = {}\ndylib_sha256 = {}\ndylib_path = {}\n\
             api_line = {}\nnative_abi = {}\ntarget_triple = {}\n",
            quoted(&e.id),
            quoted(&e.version),
            quoted(&e.source_sha256),
            quoted(&e.dylib_sha256),
            quoted(&e.dylib_path),
            quoted(&e.api_line),
            e.native_abi,
            quoted(&e.target_triple),
        ));
    }
    text
}

/// A library file of `bytes` named after `id` in `dir`.
fn library(dir: &Path, id: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(format!("lib{id}.bin"));
    fs::write(&path, bytes).expect("the library is written");
    path
}

fn problems(text: &str) -> Vec<(String, EntryProblem)> {
    let (_, dropped) = NativeIndex::parse(text).expect("the index parses");
    dropped.into_iter().map(|d| (d.id, d.why)).collect()
}

#[test]
fn index_parses_w412_schema_and_verifies_sha256() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mods = dir.path().join("mods");
    fs::create_dir_all(&mods).expect("the mods folder");
    let alpha = entry("alpha", &library(dir.path(), "alpha", b"alpha code"));
    let beta = entry("beta", &library(dir.path(), "beta", b"beta code"));
    fs::write(mods.join(NATIVE_INDEX_FILE), index_text(1, &[alpha.clone(), beta.clone()])).expect("index");

    let (index, dropped) = NativeIndex::read(&mods).expect("the index reads");
    assert_eq!(dropped, vec![]);
    assert_eq!(index.builds, vec![alpha.clone(), beta.clone()], "every field of the launcher's schema is kept");
    assert_eq!(index.find("beta"), Some(&beta));
    assert_eq!(index.find("gamma"), None);

    // The hash is the file's: one changed byte drops only that build.
    fs::write(&beta.dylib_path, b"beta codf").expect("tampered");
    let (index, dropped) = NativeIndex::read(&mods).expect("the index reads");
    assert_eq!(index.builds, vec![alpha]);
    assert_eq!(dropped.len(), 1);
    assert_eq!((dropped[0].id.as_str(), &dropped[0].why), ("beta", &EntryProblem::DylibChanged));

    // No index at all is an empty index, not an error.
    let (index, dropped) = NativeIndex::read(dir.path()).expect("no index is fine");
    assert!(index.builds.is_empty() && dropped.is_empty());
}

#[test]
fn index_rejects_tampered_dylib_or_wrong_abi_or_symlink() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let good = entry("good", &library(dir.path(), "good", b"good"));
    let text = |e: &IndexEntry| index_text(1, std::slice::from_ref(e));
    assert_eq!(problems(&text(&good)), vec![]);

    let tampered = entry("tampered", &library(dir.path(), "tampered", b"before"));
    fs::write(&tampered.dylib_path, b"after!").expect("tampered");
    assert_eq!(problems(&text(&tampered)), vec![("tampered".to_owned(), EntryProblem::DylibChanged)]);

    let abi = IndexEntry { native_abi: 2, ..good.clone() };
    assert_eq!(problems(&text(&abi)), vec![("good".to_owned(), EntryProblem::WrongAbi { found: 2 })]);

    let api = IndexEntry { api_line: "2.0".to_owned(), ..good.clone() };
    assert_eq!(problems(&text(&api)), vec![("good".to_owned(), EntryProblem::ApiNotServed("2.0".to_owned()))]);
    let newer = IndexEntry { api_line: format!("1.{}", avenue_mod_api::API.minor + 1), ..good.clone() };
    assert!(matches!(problems(&text(&newer))[0].1, EntryProblem::ApiNotServed(_)));

    let missing = IndexEntry { dylib_path: dir.path().join("gone").to_string_lossy().into_owned(), ..good.clone() };
    assert!(matches!(problems(&text(&missing))[0].1, EntryProblem::DylibMissing(_)));
    let relative = IndexEntry { dylib_path: "libgood.bin".to_owned(), ..good.clone() };
    assert!(matches!(problems(&text(&relative))[0].1, EntryProblem::Malformed(_)));
    for bad in [
        IndexEntry { id: "../evil".to_owned(), ..good.clone() },
        IndexEntry { dylib_sha256: "AB".repeat(32), ..good.clone() },
        IndexEntry { source_sha256: "ab".repeat(31), ..good.clone() },
        IndexEntry { api_line: "one".to_owned(), ..good.clone() },
    ] {
        assert!(matches!(problems(&text(&bad))[0].1, EntryProblem::Malformed(_)), "{bad:?}");
    }

    // The same mod twice: neither build is used.
    let twice = index_text(1, &[good.clone(), good.clone()]);
    let (index, dropped) = NativeIndex::parse(&twice).expect("parses");
    assert!(index.builds.is_empty());
    assert_eq!(dropped[0].why, EntryProblem::Duplicate);

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        // A link to the right bytes is still a link.
        let link = dir.path().join("liblink.bin");
        symlink(&good.dylib_path, &link).expect("a link");
        let linked = IndexEntry { dylib_path: link.to_string_lossy().into_owned(), ..good.clone() };
        assert_eq!(problems(&text(&linked)), vec![("good".to_owned(), EntryProblem::DylibLink(link))]);

        // A linked index file, or a linked mods folder, refuses the whole index.
        let real = dir.path().join("real");
        fs::create_dir_all(&real).expect("a folder");
        fs::write(real.join(NATIVE_INDEX_FILE), text(&good)).expect("index");
        let mods = dir.path().join("mods");
        fs::create_dir_all(&mods).expect("a folder");
        symlink(real.join(NATIVE_INDEX_FILE), mods.join(NATIVE_INDEX_FILE)).expect("a link");
        assert!(matches!(NativeIndex::read(&mods), Err(IndexError::Link(_))));
        let linked_mods = dir.path().join("linked_mods");
        symlink(&real, &linked_mods).expect("a link");
        assert!(matches!(NativeIndex::read(&linked_mods), Err(IndexError::Link(_))));
        assert!(NativeIndex::read(&real).is_ok_and(|(index, _)| index.builds == vec![good.clone()]));
    }
}

#[test]
fn index_rejects_unknown_format_or_wrong_target() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let good = entry("good", &library(dir.path(), "good", b"good"));

    assert!(matches!(NativeIndex::parse(&index_text(2, &[good.clone()])), Err(IndexError::UnknownFormat(2))));
    assert!(matches!(NativeIndex::parse(&index_text(0, &[])), Err(IndexError::UnknownFormat(0))));
    assert!(matches!(NativeIndex::parse("[[build]]\n"), Err(IndexError::Parse(_))));
    assert!(matches!(NativeIndex::parse("format = 1\nextra = 2\n"), Err(IndexError::Parse(_))));
    let unknown_field = index_text(1, &[good.clone()]) + "surprise = 1\n";
    assert!(matches!(NativeIndex::parse(&unknown_field), Err(IndexError::Parse(_))));

    let other = if current_target_triple() == "x86_64-pc-windows-msvc" {
        "aarch64-apple-darwin"
    } else {
        "x86_64-pc-windows-msvc"
    };
    let foreign = IndexEntry { target_triple: other.to_owned(), ..good.clone() };
    assert_eq!(
        problems(&index_text(1, &[foreign, entry("kept", &library(dir.path(), "kept", b"k"))])),
        vec![("good".to_owned(), EntryProblem::WrongTarget { found: other.to_owned() })],
    );

    // An index over a mebibyte is not read.
    let mods = dir.path().join("mods");
    fs::create_dir_all(&mods).expect("a folder");
    let huge = format!("format = 1\n# {}\n", "x".repeat(1 << 20));
    fs::write(mods.join(NATIVE_INDEX_FILE), huge).expect("index");
    assert!(matches!(NativeIndex::read(&mods), Err(IndexError::TooLarge)));
}

/// The source of a small native mod. `mod_call` answers the hook's wire id (4 bytes, little-endian) and then the
/// input reversed; hook 7 is a refusal, hook 8 a caught panic, hook 9 an empty answer
/// and hook 10 a buffer that claims more bytes than it holds.
const GUEST: &str = r#"
use std::alloc::{Layout, alloc, dealloc};

#[repr(C)]
pub struct AvBuf { ptr: *mut u8, len: usize, cap: usize }

#[unsafe(no_mangle)]
pub extern "C" fn avenue_native_abi() -> u32 { if cfg!(wrong_abi) { 2 } else { 1 } }

#[unsafe(no_mangle)]
pub extern "C" fn mod_api() -> u32 { if cfg!(newer_api) { 0x0001_00ff } else { 0x0001_0000 } }

#[unsafe(no_mangle)]
pub extern "C" fn mod_alloc(len: usize) -> *mut u8 {
    if len == 0 { return std::ptr::null_mut(); }
    unsafe { alloc(Layout::from_size_align(len, 1).unwrap()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn mod_free(ptr: *mut u8, cap: usize) {
    if !ptr.is_null() { unsafe { dealloc(ptr, Layout::from_size_align(cap, 1).unwrap()) } }
}

fn answer(bytes: &[u8], out: *mut AvBuf) -> i32 {
    let cap = bytes.len() + 3;
    let ptr = mod_alloc(cap);
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
    unsafe { *out = AvBuf { ptr, len: bytes.len(), cap } };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn mod_register(ptr: *const u8, len: usize, out: *mut AvBuf) -> i32 {
    let input = unsafe { std::slice::from_raw_parts(ptr, len) };
    let mut bytes = b"registered:".to_vec();
    bytes.extend_from_slice(input);
    answer(&bytes, out)
}

#[cfg(not(no_call))]
#[unsafe(no_mangle)]
pub extern "C" fn mod_call(hook: u32, ptr: *const u8, len: usize, out: *mut AvBuf) -> i32 {
    match std::panic::catch_unwind(|| {
        let input = unsafe { std::slice::from_raw_parts(ptr, len) };
        match hook {
            7 => { answer(b"no", out); -1 }
            8 => std::panic::resume_unwind(Box::new("a guest panic")),
            9 => 0,
            10 => {
                answer(b"four", out);
                unsafe { (*out).len = (*out).cap + 1 };
                0
            }
            _ => {
                let mut bytes = hook.to_le_bytes().to_vec();
                bytes.extend(input.iter().rev());
                answer(&bytes, out)
            }
        }
    }) {
        Ok(code) => code,
        Err(_) => -2,
    }
}
"#;

/// Builds the guest with `cfg` into `dir` and returns its index entry.
fn build_guest(dir: &Path, cfg: Option<&str>) -> IndexEntry {
    let source = dir.join("guest.rs");
    fs::write(&source, GUEST).expect("the source is written");
    let name = format!("guest_{}", cfg.unwrap_or("good"));
    let out = dir.join(format!("{}{name}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX));
    let rustc = Path::new(env!("CARGO")).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(&rustc);
    command.args(["--edition", "2024", "--crate-type", "cdylib", "-C", "panic=unwind", "--crate-name", &name]);
    command.arg("-o").arg(&out).arg(&source);
    if let Some(cfg) = cfg {
        command.args(["--cfg", cfg]);
    }
    let status = command.status().expect("rustc runs");
    assert!(status.success(), "the guest builds with {}", rustc.display());
    entry(&name, &out)
}

fn load_play(entry: &IndexEntry) -> Result<DylibMod, LoadError> {
    // SAFETY: the library is the test's own guest, built just above from `GUEST`.
    unsafe { load(entry, Timing::Play) }
}

#[test]
fn a_native_library_loads_and_answers_through_its_exports() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let guest = build_guest(dir.path(), None);

    // SAFETY: as in `load_play`.
    let refused = unsafe { load(&guest, Timing::Deterministic) };
    assert_eq!(refused.err(), Some(LoadError::Deterministic), "deterministic runs never load native code");

    let module = load_play(&guest).expect("the guest loads");
    assert_eq!((module.abi(), module.api()), (1, avenue_mod_api::ApiLine::new(1, 0)));
    assert_eq!(module.register(b"me").expect("registers"), b"registered:me");
    let mut expected = 53_u32.to_le_bytes().to_vec();
    expected.extend_from_slice(b"cba");
    assert_eq!(module.call(53, b"abc").expect("answers"), expected);
    let batch = module.call(u32::MAX, b"").expect("the batch hook passes through");
    assert_eq!(batch, u32::MAX.to_le_bytes());
    assert_eq!(module.call(7, b"x"), Err(NativeCallError::Status(-1)));
    assert_eq!(module.call(8, b"x"), Err(NativeCallError::Panicked));
    assert_eq!(module.call(9, b"x"), Ok(Vec::new()));
    assert_eq!(module.call(10, b"x"), Err(NativeCallError::BadBuffer { len: 8, cap: 7 }));
    assert!(module.allocator_answers(64));
    assert!(!module.allocator_answers(0));
    drop(module);

    // Changed after the index was written: refused before it is opened.
    let mut bytes = fs::read(&guest.dylib_path).expect("the library");
    bytes.push(0);
    fs::write(&guest.dylib_path, &bytes).expect("tampered");
    assert_eq!(load_play(&guest).err(), Some(LoadError::Entry(EntryProblem::DylibChanged)));

    // Not a library at all.
    let junk = entry("junk", &library(dir.path(), "junk", b"not a library"));
    assert!(matches!(load_play(&junk), Err(LoadError::Open(_))));
}

#[test]
fn a_native_library_with_the_wrong_abi_api_or_exports_is_refused() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let wrong_abi = build_guest(dir.path(), Some("wrong_abi"));
    assert_eq!(load_play(&wrong_abi).err(), Some(LoadError::WrongAbi { found: 2 }));

    let newer = build_guest(dir.path(), Some("newer_api"));
    assert_eq!(load_play(&newer).err(), Some(LoadError::ApiNotServed { found: avenue_mod_api::ApiLine::new(1, 255) }));

    let no_call = build_guest(dir.path(), Some("no_call"));
    assert_eq!(load_play(&no_call).err(), Some(LoadError::MissingExport("mod_call")));

    // The library must say the API line its index entry says.
    let good = build_guest(dir.path(), None);
    let listed_newer = IndexEntry { api_line: format!("1.{}", avenue_mod_api::API.minor), ..good };
    assert_ne!(avenue_mod_api::API.minor, 0, "the engine serves a minor line above the guest's 1.0");
    assert!(matches!(load_play(&listed_newer), Err(LoadError::ApiMismatch { .. })));
}
