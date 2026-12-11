//! `framework::refpack`, the engine's path to the coder, gives the same bytes and the same errors as
//! `avenue_dbpf::refpack`, and both still produce the streams the engine's original coder produced.

use crate::dbpf_diff_common::{FNV_START, Rng, fnv1a};
use avenue_dbpf::refpack as new;
use framework::refpack as old;

/// Named adversarial and random inputs, including every length limit of the command encodings.
fn corpus() -> Vec<(String, Vec<u8>)> {
    let mut rng = Rng::new(1);
    let mut v: Vec<(String, Vec<u8>)> = Vec::new();
    for n in [0usize, 1, 2, 3, 4, 5, 7, 8, 111, 112, 113, 1027, 1028, 1029, 4096, 131_071, 131_072, 131_073, 300_000] {
        v.push((format!("zero {n}"), vec![0; n]));
    }
    for n in [1usize, 3, 4, 112, 113, 117, 4000, 70_000, 140_000, 262_200] {
        v.push((format!("noise {n}"), rng.noise(n)));
    }
    // A block repeated after a gap: the offset sits on each side of every encoding's reach.
    for distance in [1023usize, 1024, 1025, 16_383, 16_384, 16_385, 131_070, 131_071, 131_072, 131_073] {
        for len in [3usize, 4, 5, 10, 11, 67, 68, 1028] {
            let block = rng.noise(len.min(distance));
            let mut data = block.clone();
            data.extend(rng.noise(distance - block.len()));
            data.extend(&block);
            data.push(9);
            v.push((format!("repeat distance {distance} len {len}"), data));
        }
    }
    for period in [1usize, 2, 3, 5, 255, 4097] {
        let unit = rng.noise(period);
        v.push((format!("period {period}"), unit.iter().copied().cycle().take(200_000).collect()));
    }
    for i in 0..60 {
        let n = rng.below(6000);
        v.push((format!("mixed small {i} ({n})"), rng.mixed(n)));
    }
    for n in [150_000, 250_000, 250_001, 400_000] {
        v.push((format!("mixed large {n}"), rng.mixed(n)));
    }
    v
}

fn same_decoding(name: &str, stream: &[u8]) {
    assert_eq!(new::is_compressed(stream), old::is_compressed(stream), "{name}: is_compressed");
    assert_eq!(new::decompressed_size(stream), old::decompressed_size(stream), "{name}: decompressed_size");
    let show_new = new::decompress(stream).map_err(|e| (format!("{e:?}"), e.to_string()));
    let show_old = old::decompress(stream).map_err(|e| (format!("{e:?}"), e.to_string()));
    assert!(show_new == show_old, "{name}: decompress differs");
    assert!(new::decompress_like_game(stream) == old::decompress_like_game(stream), "{name}: game decoder differs");
}

/// FNV-1a of every compressed stream of [`corpus`] (both modes), taken from the engine's original
/// `framework::refpack` before it became a re-export of `avenue_dbpf::refpack`.
const ORIGINAL_STREAMS: u64 = 0x27D7_B68E_E336_5F28;

#[test]
fn compression_is_byte_identical_and_round_trips() {
    let (mut new_hash, mut old_hash) = (FNV_START, FNV_START);
    for (name, data) in corpus() {
        for quick in [false, true] {
            let a = new::compress(&data, quick);
            let b = old::compress(&data, quick);
            assert!(a == b, "{name} quick={quick}: streams differ ({} vs {} bytes)", a.len(), b.len());
            assert!(new::decompress(&a).is_ok_and(|d| d == data), "{name} quick={quick}: no round trip");
            same_decoding(&name, &a);
            new_hash = fnv1a(new_hash, &a);
            old_hash = fnv1a(old_hash, &b);
        }
    }
    assert_eq!(old_hash, ORIGINAL_STREAMS, "framework::refpack changed (hash {old_hash:#x})");
    assert_eq!(new_hash, ORIGINAL_STREAMS, "avenue_dbpf::refpack differs from the original");
}

/// Behaviour: damaged and hostile streams give the same result, error or zero fill in both decoders.
#[test]
fn damaged_streams_decode_identically() {
    let mut rng = Rng::new(2);
    let data = rng.mixed(3000);
    let good = old::compress(&data, false);
    for len in 0..=good.len() {
        same_decoding("truncated", &good[..len]);
    }
    for i in 0..4000 {
        let mut bad = good.clone();
        for _ in 0..=rng.below(4) {
            let at = rng.below(bad.len());
            bad[at] = rng.byte();
        }
        same_decoding(&format!("mutated {i}"), &bad);
    }
    for i in 0..4000 {
        let len = rng.below(300);
        let mut stream = vec![0x10 | u8::from(rng.below(2) == 0), 0xFB];
        if rng.below(10) == 0 {
            stream.clear();
        }
        stream.extend([0, 0, rng.byte()]);
        stream.extend(rng.noise(len));
        same_decoding(&format!("random {i}"), &stream);
    }
    // Declared sizes at and past the game decoder's 16 MiB limit.
    for stream in [&[0x10, 0xFB, 0xFF, 0xFF, 0xFF, 0xFC][..], &[0x11, 0xFB, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFC]] {
        same_decoding("huge declared size", stream);
    }
}
