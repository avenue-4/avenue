//! Checks the `HitMan` tables against the installed game binary. The test is skipped when the game is not installed.

use framework::cast::*;
use sound::hitman::opcodes;
use sound::hitman::regs;

fn binary() -> Option<Vec<u8>> {
    let p = sound::testdata::game_binary().or_else(|| sound::testdata::skip("game binary"))?;
    std::fs::read(p).ok()
}

fn i32_at(bin: &[u8], addr: u64) -> i32 {
    let o = (addr - 0x1_0000_0000).wrap::<usize>();
    i32::from_le_bytes(bin[o..o + 4].try_into().unwrap())
}

#[test]
fn track_property_defaults_match_binary() {
    let Some(bin) = binary() else { return };
    // Track property default table: 54 (property, value) pairs. Its length is set by where the following channel property table begins.
    for (k, &(p, v)) in regs::TRACK_PROPERTY_DEFAULTS.iter().enumerate() {
        let a = 0x1_00a2_22e0 + 8 * k as u64;
        assert_eq!((i32_at(&bin, a), i32_at(&bin, a + 4)), (p, v), "entry {k}");
    }
    assert_eq!(0x1_00a2_22e0 + 8 * 54, 0x1_00a2_2490u64);
}

#[test]
fn channel_property_defaults_match_binary() {
    let Some(bin) = binary() else { return };
    // Channel property default table: 29 (property, value) pairs.
    for (k, &(p, v)) in regs::CHANNEL_PROPERTY_DEFAULTS.iter().enumerate() {
        let a = 0x1_00a2_2490 + 8 * k as u64;
        assert_eq!((i32_at(&bin, a), i32_at(&bin, a + 4)), (p, v), "entry {k}");
    }
}

#[test]
fn legacy_register_table_matches_binary() {
    let Some(bin) = binary() else { return };
    // Legacy register id to property id lookup: 80 `i32` entries.
    for (k, &v) in regs::LEGACY_REGISTER_IDS.iter().enumerate() {
        assert_eq!(i32_at(&bin, 0x1_00b0_be80 + 4 * k as u64), v, "entry {k}");
    }
}

#[test]
fn docommand_jump_table_matches_opcode_table() {
    let Some(bin) = binary() else { return };
    // Command dispatch jump table: 97 `i32` offsets relative to the table base. The default target is the illegal-instruction block, and the no-op block is also a target.
    // The base is the address after the `lea` instruction plus its displacement.
    let base = 0x1_0047_bde6u64 + 0x290e;
    assert_eq!(base, 0x1_0047_e6f4);
    let target = |c: u64| (base.cast_signed() + i64::from(i32_at(&bin, base + 4 * c))).cast_unsigned();
    for c in 0..97u64 {
        let byte = (c + 1).trunc::<u8>();
        let t = target(c);
        match opcodes::opcode(byte) {
            None => assert_eq!(t, 0x1_0047_e309, "byte {byte} should be illegal"),
            Some(info) => {
                assert_ne!(t, 0x1_0047_e309, "byte {byte} ({}) is illegal in the binary", info.name);
                if info.name == "nop" {
                    assert_eq!(t, 0x1_0047_e5e9, "byte {byte} is not the no-op target");
                }
            }
        }
    }
    // The shared targets: 22/40 (gt), 6/74 (set), 70/71 (seq_kill).
    assert_eq!(target(21), target(39));
    assert_eq!(target(5), target(73));
    assert_eq!(target(69), target(70));
}

#[test]
fn legacy_mapping() {
    assert_eq!(regs::map_legacy(21), regs::VOLUME);
    assert_eq!(regs::map_legacy(13), 13); // table entry 0: unchanged
    assert_eq!(regs::map_legacy(100), 100); // > 79
    assert_eq!(regs::map_legacy(-5), -5); // never mapped
    assert_eq!(regs::map_legacy(79), regs::ROLLOFF_FACTOR);
    assert_eq!(regs::map_legacy(73), 73); // GetOriginalFrequency reads raw 73
}
