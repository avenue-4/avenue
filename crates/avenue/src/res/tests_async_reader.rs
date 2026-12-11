//! The pre-decode worker's reader and shared cache ([`super::async_reader`]) are plumbing specific to this implementation.
//! The bytes are the record's stream after the 4-byte size prefix, QFS-decompressed, so a game-thread read of a record the worker has already decompressed is a cache hit returning the same bytes.

use super::tests_decoded_cache::{compressed_dbpf, payload};
use super::tests_plugin_loading::{key, scratch_dir};
use super::*;

/// `compressed_dbpf` with its compressed record under a key no other test opens (the shared index is
/// process-wide; the last opened file listing a key wins).
fn unique_dbpf(k: ResourceKey) -> Vec<u8> {
    let le = |k: ResourceKey| [k.type_id, k.group_id, k.instance_id].iter().flat_map(|v| v.to_le_bytes()).collect();
    let (from, to): (Vec<u8>, Vec<u8>) = (le(key(1)), le(k));
    let mut b = compressed_dbpf();
    let mut i = 0;
    while i + 12 <= b.len() {
        if b[i..i + 12] == from[..] {
            b[i..i + 12].copy_from_slice(&to);
            i += 12;
        } else {
            i += 1;
        }
    }
    b
}

/// Port plumbing: live play registers the reader for the model loader's worker; the worker (another thread) reads
/// and decompresses a compressed record of an open file, and the game thread's next `DoReadRecord` of it returns the
/// same bytes without a QFS run of its own. `Close` revokes the open: the
/// worker finds nothing and nothing stays cached. Off (deterministic, automated runs) there is no reader.
#[test]
fn the_worker_decompresses_and_the_game_thread_hits() {
    install_async_reader(true);
    assert!(crate::model_background_loader::port_predecode::port_async_reader().is_some(), "reader registered");
    // Only this test's direct calls use the reader; the global stays empty for the rest of the binary.
    crate::model_background_loader::port_predecode::set_port_async_reader(None);
    let k = ResourceKey { type_id: 0x5ad0_e817, group_id: 0xa5a5_0001, instance_id: 0x0bad_f00d };
    let dir = scratch_dir("async-reader");
    let path = dir.join("a.dat").to_str().unwrap().to_string();
    std::fs::write(&path, unique_dbpf(k)).unwrap();
    let seg = PackedFileSegment::new();
    assert!(seg.init() && seg.set_path(&path) && seg.open(true, false));
    let tgi = (k.type_id, k.group_id, k.instance_id);
    let got = std::thread::spawn(move || async_reader::read_for_worker(tgi)).join().unwrap();
    assert_eq!(got.as_deref(), Some(&payload()[..]), "the worker's bytes are DoReadRecord's");
    let before = qfs_decompressions();
    assert_eq!(seg.read_record(&k).unwrap(), payload());
    assert_eq!(qfs_decompressions(), before, "the game thread's read is a hit on the worker's work");
    let id = seg.st().core.get().open_id;
    assert!(async_reader::cached(id, &k).is_some());
    assert!(seg.close());
    assert!(async_reader::cached(id, &k).is_none(), "close drops the open's bytes");
    assert_eq!(async_reader::read_for_worker(tgi), None, "and its index");
}
