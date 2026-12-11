//! Synthetic `RefPack` vectors: generated inputs round-trip through our
//! encoder and decoder, and a few tiny hand-built streams are decoded to
//! literal expected output.
use framework::cast::*;
use framework::refpack;

/// Small deterministic xorshift generator so the tests need no extra crates.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next() >> 24).trunc::<u8>()).collect()
    }
}

fn inputs() -> Vec<(&'static str, Vec<u8>)> {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let text: Vec<u8> = b"the quick brown fox jumps over the lazy dog. ".iter().cycle().take(5000).copied().collect();
    // Random block repeated after a gap that is longer than the 2- and 3-byte
    // offset ranges, so the 4-byte copy command is exercised.
    let mut far = rng.bytes(20_000);
    let head = far[..300].to_vec();
    far.extend_from_slice(&head);
    // Repeat at the maximum window distance.
    let mut window = rng.bytes(131_071);
    window.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let first = window[..8].to_vec();
    window.extend_from_slice(&first);
    vec![
        ("empty", vec![]),
        ("one_byte", vec![0x42]),
        ("two_bytes", vec![1, 2]),
        ("three_same", vec![7; 3]),
        ("zeros_long_run", vec![0; 100_000]),
        ("ff_run_1028", vec![0xFF; 1028]),
        ("ff_run_1029", vec![0xFF; 1029]),
        ("ramp", (0..=255u8).cycle().take(4096).collect()),
        ("alternating", [0xAA, 0x55].iter().cycle().take(3001).copied().collect()),
        ("text", text),
        ("random_small", rng.bytes(113)),
        ("random_mid", rng.bytes(10_000)),
        ("random_large", rng.bytes(300_000)),
        ("far_repeat", far),
        ("max_window", window),
    ]
}

#[test]
fn roundtrip_synthetic_inputs() {
    for (name, data) in inputs() {
        for quick in [false, true] {
            let packed = refpack::compress(&data, quick);
            assert!(refpack::is_compressed(&packed), "{name}");
            assert_eq!(refpack::decompressed_size(&packed), Some(data.len()), "{name}");
            assert_eq!(refpack::decompress(&packed).unwrap(), data, "{name} quick={quick}");
        }
    }
}

#[test]
fn compressible_input_shrinks() {
    let packed = refpack::compress(&vec![0u8; 100_000], false);
    assert!(packed.len() < 1000, "{}", packed.len());
}

#[test]
fn compress_is_deterministic() {
    for (name, data) in inputs() {
        assert_eq!(refpack::compress(&data, false), refpack::compress(&data, false), "{name}");
    }
}

#[test]
fn hand_built_empty() {
    assert_eq!(refpack::decompress(&[0x10, 0xFB, 0, 0, 0, 0xFC]).unwrap(), b"");
}

#[test]
fn hand_built_literals_only() {
    // 0xE0 | n: (n+1)*4 literal bytes; 0xFC | k: stop with k trailing literals.
    let mut s = vec![0x10, 0xFB, 0, 0, 7, 0xE0];
    s.extend_from_slice(b"ABCD");
    s.push(0xFC | 3);
    s.extend_from_slice(b"EFG");
    assert_eq!(refpack::decompress(&s).unwrap(), b"ABCDEFG");
}

#[test]
fn hand_built_two_byte_copy() {
    // Literals "abcd", then a 2-byte command: length field 0 (copy 3), offset field 3 (4 back).
    let mut s = vec![0x10, 0xFB, 0, 0, 7, 0xE0];
    s.extend_from_slice(b"abcd");
    s.extend_from_slice(&[0x00, 0x03, 0xFC]);
    assert_eq!(refpack::decompress(&s).unwrap(), b"abcdabc");
}

#[test]
fn hand_built_overlapping_copy_makes_a_run() {
    // Literals "1234", then a 3-byte command carrying one literal ('x') and copying
    // 4+6=10 bytes from 1 back: the source overlaps the output and repeats 'x'.
    let mut s = vec![0x10, 0xFB, 0, 0, 15, 0xE0];
    s.extend_from_slice(b"1234");
    s.extend_from_slice(&[0x86, 0x40, 0x00]);
    s.push(b'x');
    s.push(0xFC);
    assert_eq!(refpack::decompress(&s).unwrap(), b"1234xxxxxxxxxxx");
}

#[test]
fn hand_built_four_byte_copy() {
    // Eight literals, then a 4-byte command: length = 5 + b3 = 5, offset = ((b1<<8)|b2) + 1 = 8.
    let mut s = vec![0x10, 0xFB, 0, 0, 13, 0xE1];
    s.extend_from_slice(b"abcdefgh");
    s.extend_from_slice(&[0xC0, 0x00, 0x07, 0x00, 0xFC]);
    assert_eq!(refpack::decompress(&s).unwrap(), b"abcdefghabcde");
}

#[test]
fn malformed_streams_are_rejected() {
    assert!(refpack::decompress(&[]).is_err());
    assert!(refpack::decompress(&[0x00, 0x00, 0x00, 0x00, 0x00, 0xFC]).is_err());
    // Copy before any output exists.
    assert!(refpack::decompress(&[0x10, 0xFB, 0, 0, 3, 0x00, 0x00, 0xFC]).is_err());
    // Truncated literal run.
    assert!(refpack::decompress(&[0x10, 0xFB, 0, 0, 4, 0xE0, b'a']).is_err());
    // Declared size does not match the decoded size.
    assert!(refpack::decompress(&[0x10, 0xFB, 0, 0, 9, 0xFC]).is_err());
}
