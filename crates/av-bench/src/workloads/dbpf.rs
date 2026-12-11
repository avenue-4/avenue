//! DBPF archives: parsing the index every plugin and save is opened with, and the keyed record
//! reads (with `RefPack` decompression) that follow it.

use std::hint::black_box;
use std::io::Cursor;

use persist::dbpf::TGI;
use persist::{DBPF, DBPFWriter};

use super::Lcg;
use crate::harness::{BenchSpec, FOLD_SEED, Iteration, fold};

/// Records in the archive.
const RECORDS: u32 = 4096;
/// Records looked up and read per iteration.
const READS: u32 = 1024;
/// The record types, as a plugin archive mixes exemplars, textures, models and text.
const TYPES: [u32; 4] = [0x6534_284a, 0x7ab5_0e44, 0x5ad0_e817, 0x2026_960b];

pub fn specs() -> Vec<BenchSpec> {
    vec![
        BenchSpec { name: "dbpf_index_and_read/index_parse_4k", ops_per_iter: u64::from(RECORDS), build: index_parse },
        BenchSpec {
            name: "dbpf_index_and_read/lookup_read_1k_of_4k",
            ops_per_iter: u64::from(READS),
            build: lookup_read,
        },
    ]
}

fn tgi(i: u32) -> TGI {
    TGI { type_id: TYPES[(i % 4) as usize], group_id: 0x1abe_787d + (i % 7), instance_id: i.wrapping_mul(0x9e37_79b9) }
}

/// The bytes of record `i`: 64 to 1024 bytes of repeating structure, so half the records compress.
fn record(i: u32, rng: &mut Lcg) -> Vec<u8> {
    let len = 64 + rng.below(961) as usize;
    if i % 2 == 0 {
        (0..len).map(|j| u8::try_from((j / 8) % 16).unwrap_or(0) ^ i.to_le_bytes()[0]).collect()
    } else {
        (0..len).map(|_| rng.next_u32().to_le_bytes()[0]).collect()
    }
}

/// An in-memory archive of `RECORDS` records written with compression on: the compressible ones
/// are stored RefPack-compressed and listed in the directory record, the rest stored as they are.
pub(crate) fn archive() -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let mut writer = DBPFWriter::new();
    writer.enable_compression_all(true);
    let mut rng = Lcg(0xdb9f);
    for i in 0..RECORDS {
        writer.write_record(&mut out, tgi(i), &record(i, &mut rng)).expect("in-memory write");
    }
    writer.flush(&mut out).expect("in-memory flush");
    out.into_inner()
}

/// Opening the archive: header, the index of every record, and the directory of compressed ones.
fn index_parse() -> Iteration {
    let bytes = archive();
    Box::new(move || {
        let dbpf = DBPF::read(&mut Cursor::new(black_box(bytes.as_slice()))).expect("valid archive");
        let mut hash = fold(FOLD_SEED, dbpf.entry_count() as u64);
        hash = fold(hash, dbpf.compressed_entry_count() as u64);
        fold(hash, u64::from(dbpf.header.index_entry_count))
    })
}

/// Looking records up by key and reading them, decompressing the compressed ones.
fn lookup_read() -> Iteration {
    let bytes = archive();
    let dbpf = DBPF::read(&mut Cursor::new(bytes.as_slice())).expect("valid archive");
    let mut rng = Lcg(0x4ead);
    let keys: Vec<TGI> = (0..READS).map(|_| tgi(rng.below(RECORDS))).collect();
    Box::new(move || {
        let mut reader = Cursor::new(bytes.as_slice());
        let mut hash = FOLD_SEED;
        for key in &keys {
            let entry = dbpf.get_entry(black_box(key)).expect("every key is in the archive");
            let data = dbpf.read_entry(&mut reader, entry).expect("readable record");
            hash = fold(hash, data.len() as u64);
            hash = fold(hash, u64::from(data[data.len() / 2]));
        }
        hash
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: the archive indexes every record plus its directory, about half compressed, and a
    /// read returns the original bytes of a compressed and of a stored record.
    /// Why: the read benchmark must exercise both the decompressing and the plain path.
    #[test]
    fn the_archive_round_trips_both_kinds_of_record() {
        let bytes = archive();
        let dbpf = DBPF::read(&mut Cursor::new(bytes.as_slice())).unwrap();
        assert_eq!(dbpf.entry_count(), RECORDS as usize + 1);
        let compressed = dbpf.compressed_entry_count();
        assert!(compressed > RECORDS as usize / 4 && compressed < RECORDS as usize, "{compressed} compressed");
        let mut rng = Lcg(0xdb9f);
        let originals: Vec<Vec<u8>> = (0..4).map(|i| record(i, &mut rng)).collect();
        let mut reader = Cursor::new(bytes.as_slice());
        for (i, original) in originals.iter().enumerate() {
            let entry = dbpf.get_entry(&tgi(u32::try_from(i).unwrap())).unwrap();
            assert_eq!(entry.compressed, i % 2 == 0, "record {i}");
            assert_eq!(&dbpf.read_entry(&mut reader, entry).unwrap(), original, "record {i}");
        }
    }

    /// Behaviour: the record keys are distinct.
    /// Why: a duplicate key would overwrite a record and shrink the index being measured.
    #[test]
    fn record_keys_are_distinct() {
        let mut keys: Vec<TGI> = (0..RECORDS).map(tgi).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), RECORDS as usize);
    }
}
