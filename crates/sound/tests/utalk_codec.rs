//! The `UTalk` decoder on pseudo-random streams (no shipped record uses the
//! format): decoding is deterministic, advances through the stream, and the
//! data source hands out bounded, repeatable chunks.

use framework::cast::*;
use sound::gzsound::datasource::utalk_codec::{self, F_OUT, UtalkState};

const UT_BUF: usize = 65536;

fn stream(seed: u32) -> Vec<u8> {
    let mut lcg: u32 = 0x5A17u32.wrapping_add(seed.wrapping_mul(7919));
    let mut v = Vec::with_capacity(UT_BUF + 64);
    for _ in 0..UT_BUF {
        lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
        v.push((lcg >> 24) as u8);
    }
    v.extend_from_slice(&[0u8; 64]);
    v
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Decode `frames` frames of stream `s`: (bytes consumed, output bytes) per frame.
fn decode(s: u32, frames: usize) -> (UtalkState, Vec<(usize, Vec<u8>)>) {
    let data = stream(s);
    let mut st = UtalkState::default();
    utalk_codec::utalkinit(&data, &mut st);
    let mut out = Vec::new();
    for _ in 0..frames {
        utalk_codec::utalkdecode(&mut st);
        let mut bytes = Vec::with_capacity(432 * 4);
        for k in 0..432 {
            // Canonicalise NaNs so the comparison is bit-exact.
            let v = st.f[F_OUT + k];
            let bits = if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() };
            bytes.extend_from_slice(&bits.to_le_bytes());
        }
        out.push((st.ptr, bytes));
    }
    (st, out)
}

#[test]
fn decoding_is_deterministic_and_advances() {
    let mut half_rate = 0;
    for s in 0..40 {
        let (st, a) = decode(s, 12);
        let (_, b) = decode(s, 12);
        assert_eq!(a, b, "stream {s}");
        if st.reduced_bw != 0 {
            half_rate += 1;
        }
        let mut prev = 0;
        for (i, (ptr, _)) in a.iter().enumerate() {
            assert!(*ptr > prev, "stream {s} frame {i}: read position must advance");
            assert!(*ptr <= UT_BUF + 64, "stream {s} frame {i}: read position out of range");
            prev = *ptr;
        }
        // A frame is not silence and consecutive frames differ.
        assert!(a[0].1.iter().any(|&x| x != 0), "stream {s}");
        assert_ne!(a[0].1, a[1].1, "stream {s}");
    }
    // Both bandwidth modes occur among the pseudo-random streams.
    assert!(half_rate > 0 && half_rate < 40, "{half_rate} half-rate streams");
}

#[test]
fn different_streams_decode_differently() {
    let (_, a) = decode(1, 1);
    let (_, b) = decode(2, 1);
    assert_ne!(a[0].1, b[0].1);
}

#[test]
fn read_part_is_bounded_and_repeatable() {
    use sound::gzsound::datasource::utalk::SndSegmentDataSourceUTalk;
    use sound::interfaces::SndDataSource;
    let sizes = [864usize, 1728, 100, 2, 4000, 0];
    for s in 0..10u32 {
        for &size in &sizes {
            let run = || {
                let src = SndSegmentDataSourceUTalk::new(0x2026960B, 1, 2);
                src.install_stream_for_test(&stream(s));
                let mut out = vec![0xABu8; 8192];
                let r1 = src.read_part(&mut out[..size]);
                let h1 = fnv(&out[..size]);
                let r2 = src.read_part(&mut out[..size]);
                let h2 = fnv(&out[..size]);
                (r1, h1, r2, h2, src.ended_flag())
            };
            let (r1, _, r2, _, _) = run();
            assert!(r1.wrap::<usize>() <= size && r2.wrap::<usize>() <= size, "stream {s} size {size}: {r1} {r2}");
            assert_eq!(run(), run(), "stream {s} size {size}");
            if size == 0 {
                assert_eq!((r1, r2), (0, 0));
            }
        }
    }
}
