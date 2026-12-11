//! Exercises the fast compressor (`FastCompression3`) on a fixed input. It covers compressing the data, querying the decompressed length and the maximum compressed size needed, validating compressed data, decompressing it, and enabling quick compression.

use std::fmt::Write as _;

use persist::fast_compression::{Compressor, FastCompression3};

/// 256 bytes with repeats (so refpack emits all command kinds): word i = pattern of i % 13.
fn input() -> Vec<u8> {
    (0..64u32).flat_map(|i| ((i % 13) * 0x0103_0507).to_le_bytes()).collect()
}

/// The first 64 bytes of the compressed `input()` (66 bytes in all): the little-endian u32 size,
/// the QFS magic `10 FB`, the 24-bit big-endian decompressed length (256), then the refpack
/// commands. The original gives the same bytes with and without quick compression.
const FIRST_64_BYTES: &str = "dst 66 0 0 0 16 251 0 1 0 1 0 0 235 7 5 3 1 14 10 6 2 21 15 9 3 28 20 12 4 35 25 15 5 42 30 18 6 49 35 21 7 56 40 24 8 63 45 27 9 70 50 30 10 77 55 33 11 84 60 36 12 192 0 51";

fn port(quick: bool) -> String {
    let c = FastCompression3::new();
    c.enable_quick_compression(quick);
    let src = input();
    let mut dst = vec![0u8; 2048];
    let mut n = 0;
    let ok = c.compress_data(&src, &mut dst, &mut n);
    let mut s = format!("ok {}\nlen {}\ndst", u8::from(ok), n);
    for b in &dst[..64] {
        let _ = write!(s, " {b}");
    }
    let _ = writeln!(s, "\ndlen {}", c.get_length_of_decompressed_data(&dst));
    let _ = writeln!(s, "max {}", c.get_max_length_required_for_compressed_data(1000));
    let _ = writeln!(s, "valid {}", u8::from(c.validate_compressed_data(&dst, 7)));
    let _ = writeln!(s, "invalid {}", u8::from(c.validate_compressed_data(&src, 256)));
    let mut out = vec![0u8; 512];
    let mut m = 0;
    let _ = writeln!(s, "dok {}", u8::from(c.decompress_data(&dst[..n as usize], &mut out, &mut m)));
    let _ = writeln!(s, "m {m}");
    assert_eq!(&out[..m as usize], &src[..]);
    s
}

/// Compression with and without quick mode gives the same 66-byte stream, which validates,
/// reports its decompressed length and decompresses back to the input; the source itself is not
/// a QFS stream.
#[test]
fn compress_round_trips_and_answers_the_queries() {
    let want = format!("ok 1\nlen 66\n{FIRST_64_BYTES}\ndlen 256\nmax 2524\nvalid 1\ninvalid 0\ndok 1\nm 256");
    for quick in [false, true] {
        assert_eq!(port(quick).trim_end(), want, "quick={quick}");
    }
}
