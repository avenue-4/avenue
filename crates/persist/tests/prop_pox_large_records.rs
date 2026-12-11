//! Large records survive a write and read back byte for byte: a ~6 MB record, one just under the 16,000,000-byte
//! compression limit, and one over it (stored raw). Prop-pox cities carry records of this size.

use persist::DBPF;
use persist::DBPFWriter;
use persist::dbpf::TGI;
use std::io::Cursor;

/// Record sizes: well inside the compression range, just inside its upper bound, and just past it.
const SIZES: [usize; 3] = [6 * 1024 * 1024, 15_900_000, 17 * 1024 * 1024];
const COMPRESSION_LIMIT: usize = 16_000_000;

/// Compressible but not trivial data: a 64 KiB pseudo-random block repeated with a small change per repetition.
fn sample(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    let mut block = vec![0u8; 64 * 1024];
    for b in &mut block {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *b = (state >> 24) as u8;
    }
    let mut out = Vec::with_capacity(len);
    let mut n = 0u8;
    while out.len() < len {
        block[0] = n;
        n = n.wrapping_add(1);
        let take = block.len().min(len - out.len());
        out.extend_from_slice(&block[..take]);
    }
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    !data.iter().fold(!0u32, |crc, &b| table[((crc ^ u32::from(b)) & 0xff) as usize] ^ (crc >> 8))
}

fn write_all(records: &[(TGI, Vec<u8>)]) -> Vec<u8> {
    let mut file = Cursor::new(Vec::new());
    let mut writer = DBPFWriter::new();
    writer.enable_compression_all(true);
    for (tgi, data) in records {
        writer.write_record(&mut file, *tgi, data).unwrap();
    }
    writer.flush(&mut file).unwrap();
    file.into_inner()
}

/// Behaviour: every large record reads back byte for byte with a matching checksum; the ones inside the
/// compression range are stored compressed with their true length in the directory, the one over it is stored raw.
#[test]
fn large_records_round_trip_across_the_compression_limit() {
    let records: Vec<(TGI, Vec<u8>)> = SIZES
        .iter()
        .enumerate()
        .map(|(i, &len)| {
            (
                TGI { type_id: 0xb400_0400, group_id: 0x1000 + i as u32, instance_id: i as u32 },
                sample(len, 7 + i as u32),
            )
        })
        .collect();
    let bytes = write_all(&records);

    let mut reader = Cursor::new(bytes);
    let dbpf = DBPF::read(&mut reader).unwrap();
    for (tgi, data) in &records {
        let entry = dbpf.get_entry(tgi).unwrap_or_else(|| panic!("record {tgi:?} is in the index")).clone();
        let back = dbpf.read_entry(&mut reader, &entry).unwrap();
        assert_eq!(back.len(), data.len(), "length of {tgi:?}");
        assert_eq!(crc32(&back), crc32(data), "checksum of {tgi:?}");
        assert!(back == *data, "bytes of {tgi:?}");
        if data.len() <= COMPRESSION_LIMIT {
            assert!(entry.compressed, "{} bytes is in the compression range", data.len());
            assert_eq!(entry.decompressed_size, Some(data.len() as u32), "directory length of {tgi:?}");
        } else {
            assert!(!entry.compressed, "{} bytes is over the compression limit", data.len());
            assert_eq!(entry.size as usize, data.len());
        }
    }
    assert_eq!(dbpf.compressed_entry_count(), 2);
}

/// Behaviour: rewriting a large record in place keeps the others intact and the file readable.
#[test]
fn rewriting_a_large_record_keeps_the_rest() {
    let a = TGI { type_id: 0xb400_0400, group_id: 1, instance_id: 1 };
    let b = TGI { type_id: 0xb400_0400, group_id: 1, instance_id: 2 };
    let first = sample(SIZES[0], 3);
    let second = sample(SIZES[2], 5);
    let replacement = sample(SIZES[1], 9);

    let mut file = Cursor::new(Vec::new());
    let mut writer = DBPFWriter::new();
    writer.enable_compression_all(true);
    writer.write_record(&mut file, a, &first).unwrap();
    writer.write_record(&mut file, b, &second).unwrap();
    writer.write_record(&mut file, a, &replacement).unwrap();
    writer.flush(&mut file).unwrap();

    let mut reader = Cursor::new(file.into_inner());
    let dbpf = DBPF::read(&mut reader).unwrap();
    let ea = dbpf.get_entry(&a).unwrap().clone();
    let eb = dbpf.get_entry(&b).unwrap().clone();
    assert!(dbpf.read_entry(&mut reader, &ea).unwrap() == replacement);
    assert!(dbpf.read_entry(&mut reader, &eb).unwrap() == second);
}
