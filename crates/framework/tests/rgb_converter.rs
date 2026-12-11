//! `framework::rgb_color_converter` covers `Format`, `SetFormats` and `Convert`. `port_output` prints the format masks, a hash of every lookup table and a hash of the converted bytes for every pair of formats. The test checks a selection of those lines against expected values.

use framework::cast::*;
use framework::rgb_color_converter::{Format, RGBColorConverter};
use std::fmt::Write;

fn fnv1a(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3))
}

fn object_bytes(c: &RGBColorConverter) -> Vec<u8> {
    let mut v: Vec<u8> = c.table.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
    v.extend(c.src_bytes.to_le_bytes());
    v.extend(c.dst_bytes.to_le_bytes());
    v
}

struct Lcg(u32);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 ^ (self.0 >> 16)
    }
}

fn port_output() -> String {
    let mut out = String::new();
    let mut f: Vec<Format> = Vec::new();
    for t in 0..12 {
        let x = Format::from_color_type(t);
        writeln!(out, "format {t} {} {:x} {:x} {:x} {:x}", x.bits, x.alpha, x.red, x.green, x.blue).unwrap();
        f.push(x);
    }
    let fm = |bits, alpha, red, green, blue| Format { bits, alpha, red, green, blue };
    f.extend([
        fm(24, 0, 0xFF0000, 0xFF00, 0xFF),
        fm(24, 0, 0xFF, 0xFF00, 0xFF0000),
        fm(32, 0xFF, 0xFF00, 0xFF0000, 0xFF000000),
        fm(16, 0, 0x3F, 0xFC0, 0),
        fm(24, 0x800000, 0x7C0000, 0x3F, 0xF00),
        fm(8, 0, 0xE0, 0x1C, 0x3),
        fm(16, 0x8001, 0x7C00, 0x3E0, 0x1E),
    ]);
    let n = f.len();
    for d in 0..n {
        for s in 0..n {
            let c = RGBColorConverter::new(&f[d], &f[s]);
            writeln!(out, "table {d} {s} {:016x} {} {}", fnv1a(&object_bytes(&c)), c.src_bytes, c.dst_bytes).unwrap();
        }
    }
    for d in 0..n {
        for s in 0..n {
            let c = RGBColorConverter::new(&f[d], &f[s]);
            let (w, h) = (1 + (d * 7 + s) % 9, 1 + (d + s * 3) % 6);
            let (sstride, dstride) = (w * 4 + 3, w * 4 + 5);
            let mut lcg = Lcg((d * 131 + s).trunc::<u32>());
            let src: Vec<u8> = (0..64 * 64).map(|_| lcg.next().trunc::<u8>()).collect();
            let mut dst = vec![0xABu8; 64 * 64];
            c.convert(&mut dst, dstride, &src, sstride, w.trunc::<u32>(), h.trunc::<u32>());
            writeln!(out, "convert {d} {s} {w}x{h} {:016x}", fnv1a(&dst[..dstride * h + 8])).unwrap();
        }
    }
    let c = RGBColorConverter::new(&f[9], &f[4]);
    let mut lcg = Lcg(77);
    let src: Vec<u8> = (0..64 * 64).map(|_| lcg.next().trunc::<u8>()).collect();
    let mut dst = vec![0u8; 64 * 64];
    // SAFETY: dst is a 4096-byte buffer; offset 160 is inside it.
    let dst_start = unsafe { dst.as_mut_ptr().add(40 * 4) };
    // SAFETY: src is a 4096-byte buffer; offset 90 is inside it.
    let src_start = unsafe { src.as_ptr().add(30 * 3) };
    // SAFETY: the negative strides walk 4 rows upwards over 10 pixels of 4/3 bytes, all inside the buffers; the two
    // buffers are distinct allocations.
    unsafe { c.convert_raw(dst_start, -40, src_start, -30, 10, 4) };
    writeln!(out, "negative {:016x}", fnv1a(&dst[..41 * 4])).unwrap();
    out
}

/// The lines of `port_output` that matter are: `Format` for color types 0..11 (bits and masks, with unknown types giving an empty format); the lookup tables built by `SetFormats` (hash, source and destination byte counts per format pair); and the bytes `Convert` writes for several pairs, including negative strides.
#[test]
fn rgb_converter_matches_the_original() {
    let out = port_output();
    let lines: Vec<&str> = out.lines().collect();
    let formats = [
        "format 0 0 0 0 0 0",
        "format 1 0 0 0 0 0",
        "format 2 0 0 0 0 0",
        "format 3 0 0 0 0 0",
        "format 4 16 0 7c00 3e0 1f",
        "format 5 16 0 f800 7e0 1f",
        "format 6 16 8000 7c00 3e0 1f",
        "format 7 16 f000 f00 f0 f",
        "format 8 32 0 ff0000 ff00 ff",
        "format 9 32 ff000000 ff0000 ff00 ff",
        "format 10 0 0 0 0 0",
        "format 11 0 0 0 0 0",
    ];
    assert_eq!(lines[..formats.len()], formats);
    let picked = [
        "table 0 12 2e7a9841cccac3e6 3 0",
        "table 4 8 28c5d370c7f6ea63 4 2",
        "table 4 9 28c5d370c7f6ea63 4 2",
        "table 8 4 2347ee350e5ef3c3 2 4",
        "table 9 4 1c3f402ffeeccf43 2 4",
        "table 11 14 9394b514961e5141 4 0",
        "table 18 7 c16802690fab1c65 2 2",
        "convert 0 4 5x1 6b0d33cd1443f12a",
        "convert 4 8 1x5 e647d97a30caa14d",
        "convert 4 9 2x2 30f1477270f50e0e",
        "convert 8 4 7x3 3407d4c0de496a1f",
        "convert 9 4 5x4 4e866c2a9a707cd2",
        "convert 11 14 2x6 55643a78f28b9ad7",
        "negative 58cf019f992e3ad7",
    ];
    let got: Vec<&str> = lines.iter().copied().filter(|l| picked.contains(l)).collect();
    assert_eq!(got, picked);
}
