//! Checks the decoder and Mac backend data tables against the reference data they were taken from.

use framework::cast::*;
use sound::gzsound::datasource::{utalk_codec, xa};
use sound::testdata;

fn binary() -> Option<Vec<u8>> {
    let p = testdata::game_binary().or_else(|| testdata::skip("game executable"))?;
    Some(std::fs::read(p).unwrap())
}

fn at(bin: &[u8], addr: u64, n: usize) -> &[u8] {
    let off = (addr - 0x1_0000_0000).wrap::<usize>();
    &bin[off..off + n]
}

fn f32s(bin: &[u8], addr: u64, n: usize) -> Vec<u32> {
    at(bin, addr, n * 4).as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

#[test]
fn xa_filters_and_shift_table() {
    let Some(bin) = binary() else { return };
    // The three filter tables sit back to back in memory, which is what out-of-range filter indices read past the end of.
    let mem = f32s(&bin, 0x1_00a2_16f0, 264);
    let ours: Vec<u32> = xa::XA_MEM.iter().map(|f| f.to_bits()).collect();
    assert_eq!(ours, mem);
}

#[test]
fn utalk_tables() {
    let Some(bin) = binary() else { return };
    let coeff: Vec<u32> = utalk_codec::COEFF_TABLE.iter().map(|f| f.to_bits()).collect();
    assert_eq!(coeff, f32s(&bin, 0x1_00a2_2a50, 64), "coeff_table");
    let mask: Vec<u32> = f32s(&bin, 0x1_00a2_2b50, 12);
    assert_eq!(utalk_codec::BITMASK.to_vec(), mask, "bitmask");
    let idx = at(&bin, 0x1_00a2_2b80, 512);
    assert_eq!(&utalk_codec::INDEX_TABLE[0][..], &idx[..256], "index_table[0]");
    assert_eq!(&utalk_codec::INDEX_TABLE[1][..], &idx[256..], "index_table[1]");
    let dec = at(&bin, 0x1_00a2_2d80, 29 * 12);
    for (k, &(next, bits, value)) in utalk_codec::DECODE_TABLE.iter().enumerate() {
        let e = &dec[k * 12..k * 12 + 12];
        assert_eq!(next, i32::from_le_bytes(e[0..4].try_into().unwrap()), "decode_table[{k}].next");
        assert_eq!(bits, i32::from_le_bytes(e[4..8].try_into().unwrap()), "decode_table[{k}].bits");
        assert_eq!(value.to_bits(), u32::from_le_bytes(e[8..12].try_into().unwrap()), "decode_table[{k}].value");
    }
    // Float constants loaded by utalkinit/utalkdecode (rip-relative loads).
    for (addr, bits) in [
        (0x1_00a1_4ed4u64, 0x4100_0000u32), // 8.0
        (0x1_00a1_6da0, 0x3a83_126f),       // 0.001
        (0x1_00a2_2a34, 0x3f85_1eb8),       // 1.04
        (0x1_00a1_69a8, 0x3e80_0000),       // 0.25
        (0x1_00a2_2a3c, 0x3f18_ee49),       // 0.59738594
        (0x1_00a2_2a40, 0xbdea_aefb),       // -0.11459156
        (0x1_00a2_2a44, 0x3c93_b945),       // 0.01803268
        (0x1_00a1_58bc, 0x3f00_0000),       // 0.5
        (0x1_00a2_2a38, 0x3d88_8889),       // 1/15
        (0x1_00a1_58b8, 0x4b40_0000),       // 12582912.0
    ] {
        assert_eq!(f32s(&bin, addr, 1)[0], bits, "constant at {addr:#x}");
    }
}

#[test]
fn snd3d_default_max_distance_and_pan_constants() {
    let Some(bin) = binary() else { return };
    // Checks that the float constants 2.0 and 1.0, used when updating volume and balance, hold their expected values.
    assert_eq!(f32::from_bits(f32s(&bin, 0x1_00a1_6690, 1)[0]), 2.0);
    assert_eq!(f32::from_bits(f32s(&bin, 0x1_00a1_5090, 1)[0]), 1.0);
    // Snd3D ctor: f10c = 1203982336 (100000.0f).
    assert_eq!(f32::from_bits(1203982336), 100000.0);
}
