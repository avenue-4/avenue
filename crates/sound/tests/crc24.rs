//! The sound key hash: CRC-24 of the sound name, with the high byte forced
//! to 0xFF to form the resource instance id.
//!
//! The hash is the `OpenPGP` CRC-24 (RFC 4880: polynomial 0x864CFB, initial
//! value 0xB704CE), with an optional ASCII lower-casing of the input.

use sound::sound_id_from_name;

/// Bit-by-bit reference implementation straight from the RFC 4880 definition.
fn reference_crc24(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0x00B7_04CE;
    for &b in bytes {
        crc ^= u32::from(b) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x0100_0000 != 0 {
                crc ^= 0x0186_4CFB;
            }
        }
    }
    crc & 0x00FF_FFFF
}

#[test]
fn known_answer_vectors() {
    // Initial value for empty input; the standard check string of CRC-24/OPENPGP.
    assert_eq!(framework::crc24(b"", false), 0x00B7_04CE);
    assert_eq!(framework::crc24(b"123456789", false), 0x0021_CF02);
}

#[test]
fn matches_bitwise_reference_on_many_inputs() {
    let names =
        ["Taxi", "garbage", "my_sim_died", "adv_const", "x", "A much longer name with spaces, 123 and punctuation!"];
    for name in names {
        assert_eq!(framework::crc24(name.as_bytes(), false), reference_crc24(name.as_bytes()), "{name}");
        let lower = name.to_ascii_lowercase();
        assert_eq!(framework::crc24(name.as_bytes(), true), reference_crc24(lower.as_bytes()), "{name} (lower)");
    }
    let mut x: u32 = 1;
    let bytes: Vec<u8> = (0..1000)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((x >> 24) as u8).max(1)
        })
        .collect();
    for n in [1, 2, 3, 17, 255, 1000] {
        assert_eq!(framework::crc24(&bytes[..n], false), reference_crc24(&bytes[..n]), "len {n}");
    }
}

#[test]
fn case_flag_only_affects_ascii_letters() {
    assert_eq!(framework::crc24(b"Taxi", true), framework::crc24(b"taxi", false));
    assert_eq!(framework::crc24(b"Taxi", true), framework::crc24(b"TAXI", true));
    assert_ne!(framework::crc24(b"Taxi", false), framework::crc24(b"taxi", false));
    assert_eq!(framework::crc24(b"123", true), framework::crc24(b"123", false));
}

#[test]
fn hashing_stops_at_the_first_nul() {
    assert_eq!(framework::crc24(b"abc\0def", false), framework::crc24(b"abc", false));
}

#[test]
fn sound_id_sets_the_high_byte() {
    for name in ["Taxi", "garbage", "army_jumpjacks"] {
        let id = sound_id_from_name(name);
        assert_eq!(id >> 24, 0xFF, "{name}");
        assert_eq!(id & 0x00FF_FFFF, framework::crc24(name.as_bytes(), false), "{name}");
    }
}
