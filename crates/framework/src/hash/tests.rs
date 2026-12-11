use super::*;

#[test]
fn test_crc24_empty() {
    assert_eq!(crc24(b"", false), CRC24_INIT & 0xFFFFFF);
}

#[test]
fn test_crc32_empty() {
    assert_eq!(crc32(b""), CRC32_INIT);
}

#[test]
fn test_crc24_deterministic() {
    let h1 = crc24(b"SimCity", false);
    let h2 = crc24(b"SimCity", false);
    assert_eq!(h1, h2);
    assert_ne!(h1, 0);
}

#[test]
fn test_crc32_deterministic() {
    let h1 = crc32(b"SimCity");
    let h2 = crc32(b"SimCity");
    assert_eq!(h1, h2);
    assert_ne!(h1, 0);
}

#[test]
fn test_crc24_case_insensitive() {
    let h1 = crc24(b"SimCity", true);
    let h2 = crc24(b"simcity", true);
    let h3 = crc24(b"SIMCITY", true);
    assert_eq!(h1, h2);
    assert_eq!(h2, h3);
}

#[test]
fn test_crc24_case_sensitive() {
    let h1 = crc24(b"SimCity", false);
    let h2 = crc24(b"simcity", false);
    assert_ne!(h1, h2);
}

#[test]
fn test_hash_string_case_insensitive() {
    assert_eq!(hash_string("Test"), hash_string("test"));
    assert_eq!(hash_string("TEST"), hash_string("test"));
}

#[test]
fn test_crc24_fits_24_bits() {
    let h = crc24(b"anything at all here for testing", false);
    assert_eq!(h & 0xFF000000, 0);
}

#[test]
fn test_crc24_different_inputs_differ() {
    let h1 = crc24(b"alpha", false);
    let h2 = crc24(b"beta", false);
    assert_ne!(h1, h2);
}

#[test]
fn test_crc32_different_inputs_differ() {
    let h1 = crc32(b"alpha");
    let h2 = crc32(b"beta");
    assert_ne!(h1, h2);
}

#[test]
fn test_crc24_table_spot_check() {
    // Verify the table computation matches the original algorithm
    // For index 0: (0 << 16) shifted left 8 times should stay 0
    assert_eq!(CRC24_TABLE[0], 0);
    // For index 1: (1 << 16) = 0x1_0000, after 8 shifts with polynomial
    assert_ne!(CRC24_TABLE[1], 0);
    assert_eq!(CRC24_TABLE[1] & 0xFF000000, 0); // fits in lower 24 bits area
}

#[test]
fn test_crc32_table_spot_check() {
    assert_eq!(CRC32_TABLE[0], 0);
    assert_ne!(CRC32_TABLE[1], 0);
}

#[test]
fn test_crc24_stops_at_nul() {
    assert_eq!(crc24(b"abc\0def", false), crc24(b"abc", false));
}

fn crc32_bytewise_reference(input: &[u8]) -> u32 {
    let mut crc = CRC32_INIT;
    for &b in input {
        crc = (crc << 8) ^ CRC32_TABLE[((crc >> 24) ^ u32::from(b)) as usize];
    }
    crc
}

#[test]
fn test_crc32_slice_by_8_matches_bytewise_reference() {
    let mut state = 0x1234_5678u32;
    let data: Vec<u8> = (0..9000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    for len in (0..40).chain([63, 64, 65, 255, 256, 1000, 4096, 9000]) {
        assert_eq!(crc32(&data[..len]), crc32_bytewise_reference(&data[..len]), "len {len}");
    }
    for start in 1..9 {
        assert_eq!(crc32(&data[start..]), crc32_bytewise_reference(&data[start..]), "start {start}");
    }
}
