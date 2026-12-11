//! `persist::dbpf` and `persist::dbpf_writer`, the engine's paths to the DBPF reader and writer (the writer stamped
//! by the platform clock), give the same files and the same readings as `avenue_dbpf` driven with explicit time
//! stamps, and the files are still the ones the engine's original writer produced.

use std::io::{Cursor, ErrorKind, Seek};

use avenue_dbpf::dbpf as new_read;
use avenue_dbpf::dbpf_writer::DBPFWriter as NewWriter;
use framework::cast::*;
use persist::dbpf as old_read;
use persist::dbpf_writer::DBPFWriter as OldWriter;

use crate::dbpf_diff_common::{FNV_START, Rng, fnv1a};

/// The time the framework clock reports in deterministic mode.
const PINNED: u32 = 1_000_000_000;

type Key = (u32, u32, u32);

fn new_tgi(k: Key) -> new_read::TGI {
    new_read::TGI { type_id: k.0, group_id: k.1, instance_id: k.2 }
}

fn old_tgi(k: Key) -> old_read::TGI {
    old_read::TGI { type_id: k.0, group_id: k.1, instance_id: k.2 }
}

/// Everything a reader reports about `file`, as text: the two readers must produce the same text.
macro_rules! dump_with {
    ($m:ident, $file:expr) => {{
        let mut c = Cursor::new($file);
        let describe = |e: std::io::Error| format!("{:?}: {e}", e.kind());
        match $m::DBPF::read(&mut c) {
            Err(e) => format!("error {}", describe(e)),
            Ok(d) => {
                let mut out =
                    format!("{:?}\nentries {} compressed {}\n", d.header, d.entry_count(), d.compressed_entry_count());
                for e in &d.entries {
                    let raw = d.read_entry_raw(&mut c, e).map_err(describe);
                    let data = d.read_entry(&mut c, e).map_err(describe);
                    out += &format!("{e:?}\n found {:?}\n {raw:?}\n {data:?}\n", d.get_entry(&e.tgi));
                }
                out
            }
        }
    }};
}

fn assert_same_reading(file: &[u8], what: &str) {
    let (a, b) = (dump_with!(new_read, file), dump_with!(old_read, file));
    assert!(a == b, "{what}: readings differ\n{a:.600}\n---\n{b:.600}");
}

#[derive(Debug)]
enum Op {
    Write(Key, Vec<u8>),
    Delete(Key),
    Flush,
    /// Flush, read the file back and continue with a writer made from it.
    Reopen,
    CompressAll(bool),
    CompressType(u32, bool),
    CompressGroup(u32, bool),
    HoleFlags(u32),
    UserVersion(u32, u32),
}

/// The two writers and their files, driven by the same operations.
struct Pair {
    new: NewWriter,
    old: OldWriter,
    new_file: Cursor<Vec<u8>>,
    old_file: Cursor<Vec<u8>>,
    _clock: framework::clock::ThreadDeterministic,
}

impl Pair {
    fn new() -> Self {
        let clock = framework::clock::deterministic_on_this_thread(true);
        Self {
            new: NewWriter::new(PINNED),
            old: OldWriter::new(),
            new_file: Cursor::new(Vec::new()),
            old_file: Cursor::new(Vec::new()),
            _clock: clock,
        }
    }

    /// A pair that continues an existing file, both from the same bytes.
    fn open(file: &[u8]) -> Self {
        let mut pair = Self::new();
        pair.new_file = Cursor::new(file.to_vec());
        pair.old_file = Cursor::new(file.to_vec());
        pair.reopen();
        pair
    }

    fn reopen(&mut self) {
        let d = new_read::DBPF::read(&mut Cursor::new(self.new_file.get_ref())).unwrap();
        self.new = NewWriter::from_dbpf(&d, &mut self.new_file).unwrap();
        let d = old_read::DBPF::read(&mut Cursor::new(self.old_file.get_ref())).unwrap();
        self.old = OldWriter::from_dbpf(&d, &mut self.old_file).unwrap();
    }

    fn apply(&mut self, op: &Op) {
        match op {
            Op::Write(k, data) => {
                self.new.write_record(&mut self.new_file, new_tgi(*k), data).unwrap();
                self.old.write_record(&mut self.old_file, old_tgi(*k), data).unwrap();
                assert!(self.new.has_record(&new_tgi(*k)) && self.old.has_record(&old_tgi(*k)));
            }
            Op::Delete(k) => assert_eq!(self.new.delete_record(&new_tgi(*k)), self.old.delete_record(&old_tgi(*k))),
            Op::Flush | Op::Reopen => {
                self.new.flush(&mut self.new_file, PINNED).unwrap();
                self.old.flush(&mut self.old_file).unwrap();
                self.check("flush");
                if matches!(op, Op::Reopen) {
                    self.reopen();
                }
            }
            Op::CompressAll(on) => {
                self.new.enable_compression_all(*on);
                self.old.enable_compression_all(*on);
            }
            Op::CompressType(t, on) => {
                self.new.enable_compression_by_type(*t, *on);
                self.old.enable_compression_by_type(*t, *on);
            }
            Op::CompressGroup(g, on) => {
                self.new.enable_compression_by_group(*g, *on);
                self.old.enable_compression_by_group(*g, *on);
            }
            Op::HoleFlags(f) => {
                self.new.set_hole_use_flags(*f);
                self.old.set_hole_use_flags(*f);
            }
            Op::UserVersion(a, b) => {
                self.new.set_user_version(*a, *b);
                self.old.set_user_version(*a, *b);
            }
        }
        assert_eq!(
            (self.new.entry_count(), self.new.hole_count(), self.new.free_space_total()),
            (self.old.entry_count(), self.old.hole_count(), self.old.free_space_total()),
            "after {:.200}",
            format!("{op:?}")
        );
    }

    fn check(&self, what: &str) {
        let (a, b) = (self.new_file.get_ref(), self.old_file.get_ref());
        let first = a.iter().zip(b).position(|(x, y)| x != y);
        assert!(a == b, "{what}: {} vs {} bytes, first difference at {first:?}", a.len(), b.len());
    }

    fn run(&mut self, ops: &[Op]) -> Vec<u8> {
        for op in ops {
            self.apply(op);
        }
        assert_same_reading(self.new_file.get_ref(), "final file");
        self.new_file.get_ref().clone()
    }
}

/// Several records of every kind: stored raw, compressed, empty, and at each compression size limit.
fn several_records() -> Vec<Op> {
    let mut rng = Rng::new(3);
    let mut ops = vec![Op::CompressType(2, true), Op::CompressGroup(77, true)];
    let sizes = [1usize, 11, 49, 50, 51, 1000, 140_000, 250_000, 250_001, 300_000];
    for (i, &n) in sizes.iter().enumerate() {
        let i = i.trunc::<u32>();
        ops.push(Op::Write((1, 0, i), rng.mixed(n)));
        ops.push(Op::Write((2, 0, i), rng.mixed(n)));
        ops.push(Op::Write((3, 77, i), vec![0; n]));
        ops.push(Op::Write((2, 1, i), rng.noise(n)));
    }
    ops.push(Op::Write((4, 4, 4), Vec::new()));
    ops.push(Op::Reopen);
    ops
}

/// An index with holes: records deleted, shrunk and grown, the file reopened, under every hole policy.
fn holes() -> Vec<Op> {
    let mut rng = Rng::new(4);
    let mut ops = Vec::new();
    for i in 0..40u32 {
        ops.push(Op::Write((1, 2, i), rng.mixed(40 + 37 * (i as usize % 9))));
    }
    ops.push(Op::Flush);
    for i in (0..40).step_by(3) {
        ops.push(Op::Delete((1, 2, i)));
    }
    ops.push(Op::Delete((9, 9, 9)));
    ops.push(Op::Reopen);
    for (flags, base) in [(0u32, 100u32), (1, 200), (2, 300), (3, 400)] {
        ops.push(Op::HoleFlags(flags));
        for i in 0..8 {
            let (small, large) = (1 + rng.below(200), 1 + rng.below(500));
            ops.push(Op::Write((5, flags, base + i), rng.noise(small)));
            ops.push(Op::Write((1, 2, 1 + i), rng.mixed(large)));
        }
        ops.push(Op::Delete((5, flags, base + 2)));
        ops.push(Op::Reopen);
    }
    ops.push(Op::CompressAll(true));
    ops.push(Op::Write((1, 2, 1), vec![7; 5000]));
    ops.push(Op::Reopen);
    ops.push(Op::Flush);
    ops
}

/// All header and index fields a caller controls, at their largest values.
fn largest_fields() -> Vec<Op> {
    const M: u32 = u32::MAX;
    vec![
        Op::UserVersion(M, M),
        Op::HoleFlags(M),
        Op::CompressType(M, true),
        Op::Write((M, M, M), vec![0xFF; 600]),
        Op::Write((0, 0, 0), vec![1; 600]),
        Op::CompressAll(true),
        // The directory type is never compressed, whatever is enabled.
        Op::Write((0xE86B_1EEF, 1, 2), vec![0; 600]),
        Op::Reopen,
        Op::CompressType(M, false),
        Op::CompressGroup(M, true),
        Op::Write((M, M, M - 1), vec![3; 600]),
        Op::Delete((M, M, M)),
        Op::Reopen,
    ]
}

#[test]
fn empty_file_is_byte_identical() {
    let file = Pair::new().run(&[Op::Flush]);
    assert_eq!(file.len(), 96);
    Pair::open(&file).run(&[Op::Flush, Op::Reopen, Op::Flush]);
}

/// FNV-1a of the files of the three scenarios, taken from the engine's original writer before `persist` became a
/// wrapper of `avenue_dbpf`.
const ORIGINAL_FILES: u64 = 0xC656_273B_816D_9B74;

#[test]
fn scenario_files_are_byte_identical() {
    let (mut new_hash, mut old_hash) = (FNV_START, FNV_START);
    for ops in [several_records(), holes(), largest_fields()] {
        let mut pair = Pair::new();
        pair.run(&ops);
        new_hash = fnv1a(new_hash, pair.new_file.get_ref());
        old_hash = fnv1a(old_hash, pair.old_file.get_ref());
    }
    assert_eq!(old_hash, ORIGINAL_FILES, "persist's writer changed (hash {old_hash:#x})");
    assert_eq!(new_hash, ORIGINAL_FILES, "avenue_dbpf's writer differs from the original");
}

/// Behaviour: a record one byte past the largest compressible size is stored raw; one at the limit is not.
#[test]
fn compression_upper_size_limit_matches() {
    let mut pair = Pair::new();
    let file = pair.run(&[
        Op::CompressAll(true),
        Op::Write((1, 0, 0), vec![0; 16_000_000]),
        Op::Write((1, 0, 1), vec![0; 16_000_001]),
        Op::Flush,
    ]);
    let d = new_read::DBPF::read(&mut Cursor::new(&file)).unwrap();
    assert!(d.get_entry(&new_tgi((1, 0, 0))).unwrap().compressed);
    assert!(!d.get_entry(&new_tgi((1, 0, 1))).unwrap().compressed);
}

#[test]
fn random_operation_sequences_are_byte_identical() {
    for seed in 0..60 {
        let mut rng = Rng::new(1000 + seed);
        let mut ops = Vec::new();
        for _ in 0..80 {
            let key = (1 + rng.below(3).trunc::<u32>(), rng.below(2).trunc::<u32>(), rng.below(6).trunc::<u32>());
            ops.push(match rng.below(20) {
                0..=9 => {
                    let n = if rng.below(8) == 0 { 0 } else { rng.below(1500) };
                    Op::Write(key, rng.mixed(n))
                }
                10..=12 => Op::Delete(key),
                13 => Op::Flush,
                14 => Op::Reopen,
                15 => Op::CompressAll(rng.below(2) == 0),
                16 => Op::CompressType(key.0, rng.below(2) == 0),
                17 => Op::CompressGroup(key.1, rng.below(2) == 0),
                18 => Op::HoleFlags(rng.below(4).trunc::<u32>()),
                _ => Op::UserVersion(rng.below(9).trunc::<u32>(), rng.below(9).trunc::<u32>()),
            });
        }
        ops.push(Op::Flush);
        Pair::new().run(&ops);
    }
}

/// Behaviour: with the real clock, giving avenue-dbpf the two times `persist` stamped yields the same file.
#[test]
fn the_timestamp_parameter_replaces_the_clock() {
    let _clock = framework::clock::deterministic_on_this_thread(false);
    let mut old_file = Cursor::new(Vec::new());
    let mut old = OldWriter::new();
    old.write_record(&mut old_file, old_tgi((1, 2, 3)), b"stamped").unwrap();
    old.flush(&mut old_file).unwrap();
    let old_file = old_file.into_inner();
    let stamp = |at: usize| u32::from_le_bytes(old_file[at..at + 4].try_into().unwrap());

    let mut new_file = Cursor::new(Vec::new());
    let mut new = NewWriter::new(stamp(24));
    new.write_record(&mut new_file, new_tgi((1, 2, 3)), b"stamped").unwrap();
    new.flush(&mut new_file, stamp(28)).unwrap();
    assert_eq!(new_file.into_inner(), old_file);
}

/// Behaviour: header bytes the writer does not own (flags, index minor version, reserved tail, here all ones)
/// survive a rewrite the same way in both.
#[test]
fn foreign_header_fields_survive_a_rewrite() {
    let mut file = Pair::new().run(&[Op::Write((1, 1, 1), vec![5; 100]), Op::Flush]);
    for at in (20..28).chain(60..96) {
        file[at] = 0xFF;
    }
    let out = Pair::open(&file).run(&[Op::Write((1, 1, 2), vec![6; 100]), Op::Flush]);
    assert_eq!(&out[64..96], &[0xFF; 32]);
}

/// Behaviour: truncated and corrupted files are read, or rejected with the same error, by both readers.
#[test]
fn damaged_files_read_identically() {
    let mut pair = Pair::new();
    let mut rng = Rng::new(5);
    let good = pair.run(&[
        Op::CompressType(2, true),
        Op::Write((1, 0, 0), rng.noise(60)),
        Op::Write((2, 0, 0), vec![0; 400]),
        Op::Write((2, 0, 1), rng.mixed(900)),
        Op::Write((3, 0, 0), Vec::new()),
        Op::Delete((1, 0, 0)),
        Op::Flush,
    ]);
    for len in 0..=good.len() {
        assert_same_reading(&good[..len], &format!("truncated to {len}"));
    }
    for i in 0..4000 {
        let mut bad = good.clone();
        for _ in 0..=rng.below(3) {
            let at = rng.below(bad.len());
            bad[at] = if rng.below(3) == 0 { 0xFF } else { rng.byte() };
        }
        assert_same_reading(&bad, &format!("mutation {i}"));
    }
    // Every header word at its maximum.
    for word in 1..24 {
        let mut bad = good.clone();
        bad[word * 4..word * 4 + 4].fill(0xFF);
        assert_same_reading(&bad, &format!("header word {word}"));
    }
}

/// Behaviour: a hole table that cannot be right is rejected, or filtered, the same way.
#[test]
fn damaged_hole_tables_open_identically() {
    let base = Pair::new().run(&[
        Op::Write((1, 0, 0), vec![1; 300]),
        Op::Write((1, 0, 1), vec![2; 300]),
        Op::Delete((1, 0, 0)),
        Op::Flush,
    ]);
    let word = |f: &[u8], o: usize| u32::from_le_bytes(f[o..o + 4].try_into().unwrap());
    let table = word(&base, 52) as usize;
    // (position, value): header hole count and offset, then the first table entry's offset and size.
    for (at, value) in [(48, u32::MAX), (52, u32::MAX), (table, 4), (table, u32::MAX), (table + 4, u32::MAX)] {
        let mut file = base.clone();
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        let d_new = new_read::DBPF::read(&mut Cursor::new(&file)).unwrap();
        let d_old = old_read::DBPF::read(&mut Cursor::new(&file)).unwrap();
        let new = NewWriter::from_dbpf(&d_new, &mut Cursor::new(&file));
        let old = OldWriter::from_dbpf(&d_old, &mut Cursor::new(&file));
        match (new, old) {
            (Err(a), Err(b)) => {
                assert_eq!((a.kind(), a.to_string()), (b.kind(), b.to_string()));
                assert_eq!(a.kind(), ErrorKind::InvalidData);
            }
            (Ok(a), Ok(b)) => {
                assert_eq!((a.hole_count(), a.free_space_total()), (b.hole_count(), b.free_space_total()));
                Pair::open(&file).run(&[Op::Write((1, 0, 2), vec![3; 100]), Op::Flush]);
            }
            (a, b) => panic!("{at}={value}: only one writer opened it ({} / {})", a.is_ok(), b.is_ok()),
        }
    }
}

#[test]
fn plugin_names_and_magic_match() {
    assert_eq!(new_read::DBPF_MAGIC, old_read::DBPF_MAGIC);
    assert_eq!(new_read::PLUGIN_EXTENSIONS, old_read::PLUGIN_EXTENSIONS);
    for name in ["a.dat", "a.DAT", "x/y.SC4Lot", "b.sc4desc", "c.sc4model", "d.sc4", "e.dll", ".DS_Store", "dat", ""] {
        let p = std::path::Path::new(name);
        assert_eq!(new_read::is_plugin_file_name(p), old_read::is_plugin_file_name(p), "{name}");
    }
    for data in [&b""[..], b"DB", b"DBPF", b"DBPFxx", b"xDBPF"] {
        let a = new_read::has_dbpf_magic_at_start(&mut Cursor::new(data)).unwrap();
        let b = old_read::has_dbpf_magic_at_start(&mut Cursor::new(data)).unwrap();
        assert_eq!(a, b);
    }
}

/// Behaviour: on the game's own archive both readers agree on the index and on a spread of payloads, and both
/// compressors agree on those payloads. Skipped when the game is not installed.
#[test]
fn the_installed_game_archive_reads_identically() {
    let Some(path) = framework::install_dir::game_data_dir().map(|d| d.join("SimCity_1.dat")) else { return };
    let Ok(file) = std::fs::File::open(path) else { return };
    let mut r = std::io::BufReader::new(file);
    let new = new_read::DBPF::read(&mut r).unwrap();
    r.rewind().unwrap();
    let old = old_read::DBPF::read(&mut r).unwrap();
    assert_eq!(format!("{:?}{:?}", new.header, new.entries), format!("{:?}{:?}", old.header, old.entries));
    let step = (new.entries.len() / 400).max(1);
    for (a, b) in new.entries.iter().zip(&old.entries).step_by(step) {
        let x = new.read_entry(&mut r, a).unwrap();
        let y = old.read_entry(&mut r, b).unwrap();
        assert!(x == y, "{:?}", a.tgi);
        assert!(avenue_dbpf::refpack::compress(&x, false) == framework::refpack::compress(&y, false), "{:?}", a.tgi);
    }
}
