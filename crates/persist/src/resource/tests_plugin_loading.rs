//! The opt-in plugin loader skips files with non-plugin extensions without opening them, and accepts a file only when the bytes "DBPF" appear at offset 0.
//! The whole-file header-record scan fallback is kept unchanged in [`avenue::res`].

use super::*;
use crate::dbpf::{DBPF_MAGIC, has_dbpf_magic_at_start, is_plugin_file_name};
use crate::dbpf_writer::DBPFWriter;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::PathBuf;

/// A fresh empty directory under the system temp dir, unique per test.
fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("persist-b0420-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A real DBPF written by the port's writer (`DBSegmentPackedFile` write path) with two records.
fn sample_dbpf() -> Vec<u8> {
    let mut w = DBPFWriter::new();
    let mut out = Cursor::new(Vec::new());
    w.write_record(&mut out, TGI { type_id: 1, group_id: 2, instance_id: 3 }, b"hello").unwrap();
    w.write_record(&mut out, TGI { type_id: 4, group_id: 5, instance_id: 6 }, b"world!").unwrap();
    w.flush(&mut out).unwrap();
    out.into_inner()
}

/// A reader that counts the bytes handed out, to prove the magic check does not scan.
struct Counting<R> {
    inner: R,
    read: usize,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n;
        Ok(n)
    }
}

impl<R: Seek> Seek for Counting<R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// A 1 MiB non-DBPF payload with a complete DBPF image buried at 512 KiB (what the original's
/// `FindHeaderRecord` scan would find).
fn buried_dbpf() -> Vec<u8> {
    let mut data = vec![0x5Au8; 512 * 1024];
    data.extend_from_slice(&sample_dbpf());
    data.resize(1024 * 1024, 0x5A);
    data
}

#[test]
fn non_plugin_extensions_are_skipped_without_opening() {
    let dir = temp_dir("ext");
    let mut rm = PersistResourceManager::new();
    for name in ["notes.txt", "shot.jpg", "icon.png", "manual.pdf", "index.html", ".DS_Store", "README", "plugin.dll"] {
        let p = dir.join(name);
        assert!(!is_plugin_file_name(&p), "{name}");
        // The file does not exist: a skip that opened it would fail with NotFound.
        assert!(!rm.load_plugin_from_path(&p).unwrap(), "{name}");
        // Even a real DBPF behind a non-plugin extension is not loaded.
        std::fs::write(&p, sample_dbpf()).unwrap();
        assert!(!rm.load_plugin_from_path(&p).unwrap(), "{name}");
    }
    assert_eq!(rm.archive_count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn plugin_extensions_match_case_insensitively() {
    for name in ["a.dat", "a.DAT", "b.sc4lot", "c.SC4Desc", "d.sc4model", "City - Test.sc4"] {
        assert!(is_plugin_file_name(Path::new(name)), "{name}");
    }
    for name in ["a.dat.txt", "a.sc4lot.bak", "dat", "a."] {
        assert!(!is_plugin_file_name(Path::new(name)), "{name}");
    }
}

#[test]
fn magic_check_reads_only_the_first_four_bytes() {
    let mut r = Counting { inner: Cursor::new(buried_dbpf()), read: 0 };
    assert!(!has_dbpf_magic_at_start(&mut r).unwrap());
    assert_eq!(r.read, DBPF_MAGIC.len(), "only offset 0 is read, nothing is scanned");

    let mut r = Counting { inner: Cursor::new(sample_dbpf()), read: 0 };
    assert!(has_dbpf_magic_at_start(&mut r).unwrap());
    assert_eq!(r.read, DBPF_MAGIC.len());

    // Shorter than the magic: not a DBPF, no error.
    assert!(!has_dbpf_magic_at_start(&mut Cursor::new(b"DB".to_vec())).unwrap());
    assert!(!has_dbpf_magic_at_start(&mut Cursor::new(Vec::new())).unwrap());
}

#[test]
fn large_file_with_buried_dbpf_is_rejected_at_offset_zero() {
    let dir = temp_dir("buried");
    let p = dir.join("big.dat");
    std::fs::write(&p, buried_dbpf()).unwrap();
    let mut rm = PersistResourceManager::new();
    assert!(!rm.load_plugin_from_path(&p).unwrap());
    assert_eq!(rm.archive_count(), 0);
    assert_eq!(rm.total_resources(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn valid_plugins_load_identically_to_load_archive_from_path() {
    let dir = temp_dir("valid");
    let bytes = sample_dbpf();
    let names = ["SimCity_1.dat", "lot.SC4Lot", "desc.sc4desc", "model.sc4model", "City - Test.sc4"];
    let paths: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
    for p in &paths {
        std::fs::write(p, &bytes).unwrap();
    }
    for p in &paths {
        let mut fast = PersistResourceManager::new();
        assert!(fast.load_plugin_from_path(p).unwrap(), "{}", p.display());
        let mut plain = PersistResourceManager::new();
        plain.load_archive_from_path(p).unwrap();
        assert_eq!(fast.keys().copied().collect::<Vec<_>>(), plain.keys().copied().collect::<Vec<_>>());
        for k in plain.keys() {
            assert_eq!(fast.get_resource(k).unwrap(), plain.get_resource(k).unwrap());
        }
    }

    // A mixed directory listing: only the plugins register, in the order given.
    let mut mixed = paths.clone();
    mixed.insert(2, dir.join("readme.txt"));
    mixed.push(dir.join(".DS_Store"));
    let mut rm = PersistResourceManager::new();
    assert_eq!(rm.load_plugins(&mixed).unwrap(), names.len());
    assert_eq!(rm.archive_count(), names.len());
    assert_eq!(rm.get_resource(&TGI { type_id: 1, group_id: 2, instance_id: 3 }).unwrap(), b"hello");
    // The last registered plugin wins for a shared TGI (`register_archive` order).
    assert_eq!(rm.get_resource_info(&TGI { type_id: 4, group_id: 5, instance_id: 6 }).unwrap().archive_path, paths[4]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_plugin_extension_that_is_not_dbpf_is_skipped_not_an_error() {
    let dir = temp_dir("notdbpf");
    let p = dir.join("broken.dat");
    std::fs::write(&p, b"not a package at all").unwrap();
    let mut rm = PersistResourceManager::new();
    assert!(!rm.load_plugin_from_path(&p).unwrap());
    // The strict reader still reports it as invalid.
    assert_eq!(rm.load_archive_from_path(&p).unwrap_err().kind(), io::ErrorKind::InvalidData);
    std::fs::remove_dir_all(&dir).unwrap();
}
