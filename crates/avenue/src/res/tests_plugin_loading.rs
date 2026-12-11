//! B0420 fix: the fast plugin-file check and the multi-packed directory open run with the switch on (the `plugin_scan` rule) and off (the rule off, which keeps the legacy load path).

use super::*;
use std::path::{Path, PathBuf};

/// A DBPF 1.0 with a 7.0 index (the layout `VerifyHeaderRecordIntegrity`, :5277, accepts), one
/// record per key.
pub(crate) fn dbpf_bytes(keys: &[ResourceKey]) -> Vec<u8> {
    let u = |n: usize| u32::try_from(n).unwrap();
    let mut body = Vec::new();
    let mut index = Vec::new();
    for k in keys {
        let data = [0x5au8; 8];
        let off = 96 + u(body.len());
        body.extend_from_slice(&data);
        for v in [k.type_id, k.group_id, k.instance_id, off, u(data.len())] {
            index.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut h = vec![0u8; 96];
    h[0..4].copy_from_slice(b"DBPF");
    let mut w = |o: usize, v: u32| h[o..o + 4].copy_from_slice(&v.to_le_bytes());
    w(0x04, 1);
    w(0x20, 7);
    w(0x24, u(keys.len()));
    w(0x28, 96 + u(body.len()));
    w(0x2c, u(index.len()));
    h.extend_from_slice(&body);
    h.extend_from_slice(&index);
    h
}

/// A valid DBPF placed after a 100-byte prefix and the 16-byte marker `FindHeaderRecord` looks
/// for: the original finds it by scanning, the fast path does not (offset 0 is not "DBPF").
pub(crate) fn embedded_dbpf_bytes(keys: &[ResourceKey]) -> Vec<u8> {
    let mut e = vec![0x41u8; 100];
    e.extend_from_slice(&EMBEDDED_HEADER_MARKER);
    e.extend_from_slice(&dbpf_bytes(keys));
    e
}

pub(crate) fn key(i: u32) -> ResourceKey {
    ResourceKey { type_id: 0x1234_5678, group_id: 1, instance_id: i }
}

/// A fresh, empty directory for one test.
pub(crate) fn scratch_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("avenue-b0420-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn non_plugin_extensions_are_skipped_even_when_they_hold_a_dbpf() {
    let d = scratch_dir("ext");
    let valid = dbpf_bytes(&[key(1)]);
    for name in ["readme.txt", "patch.dll", ".DS_Store", "NOEXT", "lot.sc4lot.bak"] {
        let p = d.join(name);
        std::fs::write(&p, &valid).unwrap();
        // A file whose header starts with the "DBPF" magic at offset 0 passes the database-file check.
        assert_eq!(PackedFileSegment::is_database_file(s(&p), true), 0, "{name}");
        // The fast path rejects it by name alone.
        assert!(!is_fast_plugin_file(s(&p)), "{name}");
    }
    // Decided by name: a missing non-plugin file is rejected the same way (never opened).
    assert!(!is_fast_plugin_file(s(&d.join("missing.txt"))));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn embedded_dbpf_is_rejected_on_the_fast_path() {
    let d = scratch_dir("embedded");
    let p = d.join("embedded.sc4lot");
    std::fs::write(&p, embedded_dbpf_bytes(&[key(1)])).unwrap();
    // The original scans the file and returns the embedded header's offset (FindHeaderRecord).
    assert!(PackedFileSegment::is_database_file(s(&p), true) > 0);
    assert!(!is_fast_plugin_file(s(&p)));
    // A plugin name that is not a DBPF at all, and one shorter than the 4-byte magic.
    std::fs::write(d.join("broken.dat"), b"not a dbpf").unwrap();
    std::fs::write(d.join("tiny.sc4desc"), b"DB").unwrap();
    assert!(!is_fast_plugin_file(s(&d.join("broken.dat"))));
    assert!(!is_fast_plugin_file(s(&d.join("tiny.sc4desc"))));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn valid_plugin_files_are_accepted() {
    let d = scratch_dir("valid");
    let valid = dbpf_bytes(&[key(1)]);
    for name in ["a.dat", "b.sc4lot", "c.sc4desc", "d.sc4model", "City - Test.sc4", "E.DAT", "F.SC4Lot"] {
        let p = d.join(name);
        std::fs::write(&p, &valid).unwrap();
        assert!(is_fast_plugin_file(s(&p)), "{name}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// With the fix, a ".dat" whose header is embedded is skipped before opening. Without it, the header-search fallback in open still loads it.
#[test]
fn directory_segment_skips_non_dbpf_dat_files_only_with_the_fix() {
    let d = scratch_dir("dir");
    std::fs::write(d.join("a.dat"), dbpf_bytes(&[key(1), key(2)])).unwrap();
    std::fs::write(d.join("embedded.dat"), embedded_dbpf_bytes(&[key(3)])).unwrap();
    std::fs::write(d.join("broken.dat"), b"not a dbpf").unwrap();
    let path = format!("{}/", d.display());
    let count = |fix: bool| {
        let _g = crate::mod_world::rules::publish_for_test(framework::extension::rules::RuleSet {
            plugin_scan: if fix {
                framework::extension::rules::PluginScan::ExtensionAndMagic
            } else {
                framework::extension::rules::PluginScan::OpenEveryFile
            },
            ..framework::extension::rules::RuleSet::default()
        });
        let m: SegmentRef = DirectoryFilesSegment::new();
        m.init();
        m.set_path(&path);
        assert!(m.open(true, false));
        let n = m.get_record_count();
        m.close();
        n
    };
    assert_eq!(count(true), 2, "only a.dat");
    assert_eq!(count(false), 3, "a.dat and the embedded header found by the scan");
    let _ = std::fs::remove_dir_all(&d);
}

/// The number of descriptors this process holds open right now.
#[cfg(unix)]
fn open_fd_count() -> usize {
    let dir = if Path::new("/proc/self/fd").exists() { "/proc/self/fd" } else { "/dev/fd" };
    std::fs::read_dir(dir).map_or(0, Iterator::count)
}

/// A mapped plugin keeps no descriptor: opening hundreds of files must not grow the process's fd
/// count, the first and last records stay readable, and a writer noting the path still reads back
/// the same bytes through the reopened descriptor.
#[cfg(unix)]
#[test]
fn directory_open_holds_no_descriptor_per_mapped_plugin() {
    let d = scratch_dir("fds");
    for i in 0..300u32 {
        std::fs::write(d.join(format!("p{i:04}.dat")), dbpf_bytes(&[key(i)])).unwrap();
    }
    let path = format!("{}/", d.display());
    let before = open_fd_count();
    let m: SegmentRef = DirectoryFilesSegment::new();
    m.init();
    m.set_path(&path);
    assert!(m.open(true, false));
    let grown = open_fd_count().saturating_sub(before);
    assert!(grown < 16, "{grown} descriptors stayed open for 300 mapped plugins");
    assert_eq!(m.get_record_count(), 300);
    let (first, last) = (key(0), key(299));
    let first_bytes = m.read_record(&first).expect("first record");
    assert!(m.read_record(&last).is_some(), "last record");
    note_path_written(s(&d.join("p0000.dat")));
    assert_eq!(m.read_record(&first), Some(first_bytes), "same bytes after the mapping is dropped");
    m.close();
    let _ = std::fs::remove_dir_all(&d);
}

/// A tree of plugin files in nested folders: every file holds its own key and one key shared by all,
/// plus a file that is not a DBPF and one with a broken header.
fn plugin_tree(tag: &str) -> PathBuf {
    let d = scratch_dir(tag);
    for sub in ["", "b/", "b/c/", "z/"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    for i in 0..24u32 {
        let sub = ["", "b/", "b/c/", "z/"][i as usize % 4];
        std::fs::write(d.join(format!("{sub}p{i:02}.dat")), dbpf_bytes(&[key(i), key(1000), key(2000 + i % 3)]))
            .unwrap();
        std::fs::write(d.join(format!("{sub}p{i:02}.SC4Lot")), dbpf_bytes(&[key(100 + i), key(1000)])).unwrap();
    }
    std::fs::write(d.join("broken.dat"), b"not a dbpf").unwrap();
    std::fs::write(d.join("b/notes.txt"), b"hello").unwrap();
    d
}

fn walk(dir: &Path, filter: &str) -> Vec<String> {
    let mut out = Vec::new();
    read_directory_file_entries_recursive(&format!("{}/", dir.display()), filter, &mut out);
    out
}

/// Reading the files on worker threads and installing them in list order gives the same segments, with the same keys in the same order, as opening each file in turn.
#[test]
fn parallel_parse_installs_the_same_segments_as_opening_in_turn() {
    let d = plugin_tree("par-single");
    let paths = walk(&d, "*");
    for check in [PluginCheck::None, PluginCheck::FastPlugin, PluginCheck::Database] {
        let sequential: Vec<Option<Vec<ResourceKey>>> = paths
            .iter()
            .map(|p| {
                let ok = match check {
                    PluginCheck::None => true,
                    PluginCheck::FastPlugin => is_fast_plugin_file(p),
                    PluginCheck::Database => PackedFileSegment::is_database_file(p, true) != -1,
                };
                let seg = PackedFileSegment::new();
                seg.init();
                (ok && seg.set_path(p) && seg.open(true, false)).then(|| {
                    let mut keys = Vec::new();
                    seg.for_each_index_key(&mut |k| keys.push(k));
                    keys
                })
            })
            .collect();
        let parallel: Vec<Option<Vec<ResourceKey>>> = parse_packed_files(&paths, check)
            .into_iter()
            .zip(&paths)
            .map(|(parsed, p)| {
                let parsed = parsed?;
                let seg = PackedFileSegment::new();
                seg.init();
                assert!(seg.open_parsed(parsed), "{p}");
                assert_eq!(seg.get_path(), *p);
                let mut keys = Vec::new();
                seg.for_each_index_key(&mut |k| keys.push(k));
                Some(keys)
            })
            .collect();
        assert_eq!(parallel, sequential, "{check:?}");
        assert!(parallel.iter().filter(|s| s.is_some()).count() >= 48, "{check:?}: the valid files load");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A directory segment given the one listing of the tree opens the same files, in the same order, and answers every key from the same file as one that walks the tree with its own filter, so load priority is unchanged.
#[test]
fn prelisted_directory_segment_matches_a_walking_one() {
    let d = plugin_tree("par-dir");
    let path = format!("{}/", d.display());
    let open = |prelist: bool| {
        let m = DirectoryFilesSegment::new();
        PersistDBSegment::init(&*m);
        PersistDBSegment::set_path(&*m, &path);
        if prelist {
            m.set_prelisted(walk(&d, "*"));
        }
        assert!(PersistDBSegment::open(&*m, true, false));
        m
    };
    let (walked, prelisted) = (open(false), open(true));
    let paths = |m: &DirectoryFilesSegment| m.files.borrow().iter().map(|f| f.gz.inner.get_path()).collect::<Vec<_>>();
    assert_eq!(paths(&prelisted), paths(&walked));
    assert_eq!(paths(&walked).len(), 24, "the .dat files that are DBPFs");
    assert_eq!(*prelisted.map.borrow(), *walked.map.borrow(), "the file that wins each key");
    assert_eq!(PersistDBSegment::get_resource_key_list(&*prelisted), PersistDBSegment::get_resource_key_list(&*walked));
    let shared = prelisted.map.borrow()[&key(1000)];
    assert_eq!(shared, 23, "the last listed file holds the shared key");
    let _ = std::fs::remove_dir_all(&d);
}
