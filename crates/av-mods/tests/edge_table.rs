//! The whole-cell traffic hook `EdgeTable` (API 1.1) through the runtime: a wasm guest's 64 answer bytes decode as
//! the 4×4 table, a zero-length reply declines so the next provider is asked, and a subscription needs the `traffic`
//! capability like the per-pair `EdgeDensity` hook it stands in for.

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{ModError, Mods, Timing};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{CellXZ, EdgeTableEvent, Hook, Hooks, Registrar, SimView};
use zip::write::SimpleFileOptions;

use super::support::{Recorder, entry, load, load_trusting, native, paths};

/// An asymmetric table: no entry equals its transpose's.
const TABLE: [[u16; 4]; 4] = [[1, 2, 3, 4], [11, 12, 13, 14], [21, 22, 23, 24], [31, 32, 33, 34]];

/// A guest that subscribes to `EdgeTable` and answers every call with `answer` (empty: a zero-length decline).
fn table_guest(answer: &[u8]) -> Vec<u8> {
    let bytes = answer.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    });
    let packed = (1024_u64 << 32) | u64::try_from(answer.len()).expect("small");
    let hook = Hook::EdgeTable.wire_id();
    let text = format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{bytes}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10001))
  (func (export "mod_register") (call $subscribe (i32.const {hook})))
  (func (export "mod_call") (param $hook i32) (param i32 i32) (result i64)
    (if (i32.eq (local.get $hook) (i32.const {hook})) (then (return (i64.const {packed}))))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#
    );
    wat::parse_str(text).expect("valid text")
}

/// Writes the package of the wasm mod `id` with the `traffic` capability.
fn wasm_package(dir: &Path, id: &str, code: &[u8]) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"wasm\"\ncapabilities = \
         [\"traffic\"]\n"
    );
    let file = std::fs::File::create(mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// Loads the wasm guests `(id, code)`, every one on and trusted, and checks they all run.
fn wasm_mods(dir: &Path, guests: &[(&str, Vec<u8>)]) -> Mods {
    for (id, code) in guests {
        wasm_package(dir, id, code);
    }
    let ids: Vec<&str> = guests.iter().map(|(id, _)| *id).collect();
    let mods = load_trusting(dir, vec![], &ids, &ids, Timing::Deterministic);
    for id in &ids {
        assert!(mods.is_running(id), "{id}: {:?}", mods.problems());
    }
    mods
}

fn event() -> EdgeTableEvent {
    EdgeTableEvent { cell: CellXZ { x: 5, z: 9 }, travel: 1 }
}

/// Behaviour: a guest's 64 answer bytes come back as the table, entry for entry; a guest earlier in load order that
/// replies zero bytes declines and the next one is asked; with only the decliner the site has no answer. Each call
/// sends the 9-byte event and the counters see one call per guest.
/// Why: the car-density site falls back to the per-pair hook only when every table provider declines.
#[test]
fn edge_table_reaches_a_wasm_guest_and_a_zero_length_reply_declines() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let guests = [("a_decline", table_guest(&[])), ("b_table", table_guest(&to_bytes(&TABLE)))];
    let mut mods = wasm_mods(dir.path(), &guests);
    assert!(mods.wants(Hook::EdgeTable));
    assert_eq!(mods.edge_table(&Recorder::default(), &event()), Some(TABLE));
    assert_eq!(mods.stats("a_decline").expect("loaded").calls, 1);
    assert_eq!(mods.stats("b_table").expect("loaded").calls, 1);
    let counters = mods.dispatch_counters();
    let event_bytes = u64::try_from(to_bytes(&event()).len()).expect("small");
    assert_eq!(event_bytes, 9);
    assert_eq!((counters.calls, counters.visited), (2, 2));
    assert_eq!((counters.bytes_in, counters.bytes_out), (2 * event_bytes, 32));

    let alone = tempfile::tempdir().expect("a temp folder");
    let mut mods = wasm_mods(alone.path(), &[("a_decline", table_guest(&[]))]);
    assert_eq!(mods.edge_table(&Recorder::default(), &event()), None);
    assert_eq!(mods.stats("a_decline").expect("loaded").calls, 1);
}

/// Answers every cell with [`TABLE`].
#[derive(Default)]
struct Table;

impl Hooks for Table {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeTable);
    }
    fn edge_table(&self, _view: &dyn SimView, _e: &EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
        Some(TABLE)
    }
}

/// Behaviour: a mod without the `traffic` capability loses its `EdgeTable` subscription with a declaration problem
/// that names the hook and the capability, and is never asked; the same mod with the capability answers.
/// Why: the table carries the same traffic data as `EdgeDensity`, which already needs `traffic`.
#[test]
fn edge_table_needs_the_traffic_capability() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = av_mods::Linked { locales: &[], manifest: native("plain", "[]", ""), entry: entry::<Table> };
    let mut mods = load(dir.path(), vec![linked], &["plain"], Timing::Deterministic);
    assert!(mods.is_running("plain"));
    assert!(!mods.wants(Hook::EdgeTable));
    let declared = mods.problems().iter().any(|problem| {
        matches!(problem, ModError::Declaration { message, .. }
            if message == "the hook edge_table needs the capability \"traffic\"")
    });
    assert!(declared, "{:?}", mods.problems());
    assert_eq!(mods.edge_table(&Recorder::default(), &event()), None);
    assert_eq!(mods.stats("plain").expect("loaded").calls, 0);

    let granted = tempfile::tempdir().expect("a temp folder");
    let linked =
        av_mods::Linked { locales: &[], manifest: native("granted", "[\"traffic\"]", ""), entry: entry::<Table> };
    let mut mods = load(granted.path(), vec![linked], &["granted"], Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(mods.edge_table(&Recorder::default(), &event()), Some(TABLE));
}
