//! Verifies the Freshness tables and constants against reference data.
//! Virtual addresses in the text and data segments map to file offsets by subtracting the image base.

use framework::cast::*;
use sound::freshness::tables::*;
use sound::testdata;

fn read(bin: &[u8], addr: u64, n: usize) -> &[u8] {
    let off = (addr - 0x1_0000_0000).wrap::<usize>();
    &bin[off..off + n]
}

#[test]
fn tables_match_the_binary() {
    let Some(path) = testdata::game_binary().or_else(|| testdata::skip("the game binary")) else { return };
    let bin = std::fs::read(path).unwrap();

    let raw = read(&bin, AL_CELL_PROB_MULTIPLIER_ADDR, 21 * 4);
    let table: Vec<i32> = raw.chunks(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(table, AL_CELL_PROB_MULTIPLIER, "_ZL20alCellProbMultiplier");

    let raw = read(&bin, AF_FREQ_MULT_ADDR, 14 * 8);
    let bits: Vec<u64> = raw.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(&bits[..13], &AF_FREQ_MULT_BITS[..], "afFreqMult");
    assert_eq!(bits[13], 0, "the 8 bytes after afFreqMult are zero (index 13 reads 0.0)");
    for (i, b) in AF_FREQ_MULT_BITS.iter().enumerate() {
        let v = f64::from_bits(*b);
        assert!((v - 2f64.powf(i.to_f64_lossy() / 12.0)).abs() < 1e-11, "semitone {i}");
        assert_eq!(freq_mult(i), v);
    }
    assert_eq!(freq_mult(13), 0.0);

    let d = |a: u64| f64::from_le_bytes(read(&bin, a, 8).try_into().unwrap());
    let f = |a: u64| f32::from_le_bytes(read(&bin, a, 4).try_into().unwrap());
    for i in 0..4 {
        assert_eq!(d(AUTOPAN_Z_TABLE_ADDR + 8 * i as u64), AUTOPAN_Z_TABLE[i], "d_100a22770[{i}]");
        assert_eq!(d(AUTOPAN_X_TABLE_ADDR + 8 * i as u64), AUTOPAN_X_TABLE[i], "d_100a22790[{i}]");
    }
    assert_eq!(d(AUTOPAN_PAN_SCALE_ADDR), AUTOPAN_PAN_SCALE);
    assert_eq!(d(AUTOPAN_DISTANCE_ADDR), AUTOPAN_DISTANCE);
    assert_eq!(f(EXTERNAL_DEFAULT_PITCH_ADDR), EXTERNAL_DEFAULT_PITCH);
    assert_eq!(f(EXTERNAL_VOLUME_SCALE_ADDR), EXTERNAL_VOLUME_SCALE);

    // Checks the constructor constants of the freshness score and freshness player types.
    let ints = |a: u64| -> Vec<i32> {
        read(&bin, a, 16).chunks(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()
    };
    assert_eq!(ints(0x1_00a2_2690), [0, 1024, 0, 0]);
    assert_eq!(ints(0x1_00a2_26a0), [4, 0, 0, 2]);
    assert_eq!(ints(0x1_00a2_26b0), [2, 4, 4, 120]);
    assert_eq!(ints(0x1_00a1_4f10), [1, 1, 1, 1], "cFreshPlayer x/y/z/zoom");
    assert_eq!(ints(0x1_00a2_27b0), [15, 0, 1, 0], "cFreshPlayer +0x50..+0x5c");
    assert_eq!(ints(0x1_00a2_2680), [0, 0, 2, 2], "cFreshPlayer +0x80e4..+0x80f0");
    assert_eq!(ints(0x1_00a2_27c0), [0, 1, 0, 0], "cFreshPlayer::Reseed +0x54..+0x60");
    assert_eq!(ints(0x1_00a2_2850), [100, 1000, 0, 0], "cFreshDimensionPlayer +0x138..");
    assert_eq!(ints(0x1_00a2_26c0), [0, 0, 100, 1000], "cFreshCellPlayer() +0x60..+0x6c");

    // The EngineString vtable whose halves ParseScore leaves in the exclusion
    // temporaries.
    let sym = 0x1_00a6_7880u64 + 0x10;
    assert_eq!(STRING_VTABLE_LO, (sym.trunc::<u32>()).cast_signed());
    assert_eq!(STRING_VTABLE_HI, (sym >> 32) as i32);
}

#[test]
fn x86_conversions() {
    assert_eq!(cvttsd2si(22050.0 * 1.5), 33075);
    assert_eq!(cvttsd2si(-1.9), -1);
    assert_eq!(cvttsd2si(f64::INFINITY), i32::MIN);
    assert_eq!(cvttsd2si(f64::NAN), i32::MIN);
    assert_eq!(cvttsd2si(3e9), i32::MIN);
    assert_eq!(abs_i32(-5), 5);
    assert_eq!(abs_i32(i32::MIN), i32::MIN);
}
