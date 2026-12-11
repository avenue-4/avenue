//! The coder through the engine's path: every public item `framework::refpack` re-exports behaves as before.

use super::*;
use crate::cast::*;

#[test]
fn test_is_compressed_valid() {
    assert!(is_compressed(&[0x10, 0xFB, 0x00, 0x00, 0x05]));
    assert!(is_compressed(&[0x11, 0xFB, 0x00, 0x00, 0x05, 0x00, 0x00, 0x05]));
    assert!(!is_compressed(&[0x00, 0x00, 0x00, 0x00, 0x00]));
    assert!(!is_compressed(&[0x10, 0xFA, 0x00, 0x00, 0x00]));
    assert!(!is_compressed(&[0x10, 0xFB]));
}

#[test]
fn test_decompressed_size_standard() {
    let data = [0x10, 0xFB, 0x00, 0x12, 0x34, 0xFC];
    assert_eq!(decompressed_size(&data), Some(0x1234));
}

#[test]
fn test_decompressed_size_flags() {
    let data = [0x11, 0xFB, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0xFC];
    assert_eq!(decompressed_size(&data), Some(0x0500));
}

#[test]
fn test_decompress_hand_crafted() {
    // 8 bytes of literals: header + literal-only cmd (8 bytes) + stop
    let compressed = vec![
        0x10, 0xFB, 0x00, 0x00, 0x08, 0xE1, // ((8/4 - 1) | 0xE0)
        0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0xFC,
    ];
    let result = decompress(&compressed).unwrap();
    assert_eq!(&result, b"ABCDEFGH");
}

#[test]
fn test_roundtrip_literals_only() {
    let original: Vec<u8> = (0..20).collect();
    let compressed = compress(&original, false);
    assert!(is_compressed(&compressed));
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_roundtrip_repetitive() {
    let mut original = Vec::new();
    for _ in 0..100 {
        original.extend_from_slice(b"ABCDEFGHIJKLMNOP");
    }
    let compressed = compress(&original, false);
    assert!(compressed.len() < original.len());
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_roundtrip_quick() {
    let mut original = Vec::new();
    for i in 0u8..=255 {
        original.push(i);
        original.push(i);
        original.push(i);
    }
    let compressed = compress(&original, true);
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_roundtrip_empty() {
    let original: Vec<u8> = vec![];
    let compressed = compress(&original, false);
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_roundtrip_small() {
    let original = vec![1, 2, 3];
    let compressed = compress(&original, false);
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_roundtrip_large() {
    let mut original = Vec::with_capacity(65536);
    let mut state: u32 = 42;
    for _ in 0..65536 {
        state = state.wrapping_mul(1103515245).wrapping_add(12345);
        original.push((state >> 16).trunc::<u8>() & 0x0F);
    }
    let compressed = compress(&original, false);
    assert!(compressed.len() < original.len());
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_compression_ratio() {
    // All zeros — maximum compression
    let original = vec![0u8; 4096];
    let compressed = compress(&original, false);
    assert!(compressed.len() < original.len() / 10);
    let result = decompress(&compressed).unwrap();
    assert_eq!(result, original);
}

#[test]
fn test_invalid_magic() {
    assert_eq!(decompress(&[0x00, 0x00, 0x00, 0x00, 0x00]), Err(RefPackError::InvalidMagic));
}

#[test]
fn test_size_mismatch() {
    let compressed = vec![
        0x10, 0xFB, 0x00, 0x00, 0x0A, // header says 10 bytes
        0xE1, // but only 8 literal bytes follow
        0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0xFC,
    ];
    assert_eq!(decompress(&compressed), Err(RefPackError::OutputOverflow));
}

#[test]
fn test_real_paths_from_1_dat() {
    // Real data from SimCity_1.dat — SC4PATHS train paths entry
    // TGI 0x296678F7/0x69668828/0x03001A00, 96 bytes → 135 decompressed
    let raw: &[u8] = &[
        96, 0, 0, 0, 16, 251, 0, 0, 135, 227, 83, 67, 52, 80, 65, 84, 72, 83, 13, 10, 49, 46, 48, 13, 10, 50, 2, 5, 13,
        10, 225, 45, 45, 32, 84, 114, 97, 105, 110, 3, 16, 95, 51, 95, 9, 19, 51, 0, 5, 0, 11, 4, 2, 225, 46, 57, 44,
        45, 56, 46, 48, 44, 5, 48, 48, 4, 8, 224, 45, 50, 46, 56, 12, 13, 24, 56, 2, 47, 50, 95, 12, 56, 12, 65, 0, 5,
        4, 42, 4, 60, 12, 41, 138, 0, 70, 252,
    ];
    let refpack_stream = &raw[4..]; // strip 4-byte LE size prefix
    assert!(is_compressed(refpack_stream));
    assert_eq!(decompressed_size(refpack_stream), Some(135));
    let result = decompress(refpack_stream).unwrap();
    assert_eq!(result.len(), 135);
    assert_eq!(&result[..8], b"SC4PATHS");
}

#[test]
fn test_real_3dmd_model_from_1_dat() {
    // Real data from SimCity_1.dat — 3D model entry
    // TGI 0x5AD0E817/0xBADB57F1/0x1E010400, 299 bytes → 442 decompressed
    let raw: &[u8] = &[
        43, 1, 0, 0, 16, 251, 0, 1, 186, 229, 51, 68, 77, 68, 210, 2, 0, 0, 72, 69, 65, 68, 12, 0, 0, 0, 1, 0, 5, 0,
        86, 69, 82, 84, 9, 11, 160, 4, 0, 230, 7, 0, 1, 64, 0, 128, 20, 56, 129, 191, 241, 74, 145, 64, 64, 36, 128,
        63, 0, 0, 11, 63, 146, 36, 101, 63, 215, 143, 22, 19, 125, 63, 224, 91, 107, 24, 63, 27, 19, 211, 52, 105, 226,
        129, 183, 127, 191, 165, 148, 29, 63, 65, 16, 96, 63, 20, 59, 4, 19, 3, 63, 74, 41, 16, 9, 19, 92, 224, 160,
        120, 37, 61, 20, 79, 11, 59, 248, 125, 123, 20, 19, 4, 79, 27, 19, 57, 142, 127, 20, 79, 225, 166, 105, 118,
        63, 73, 78, 68, 88, 25, 159, 54, 11, 11, 2, 0, 18, 1, 1, 2, 1, 9, 3, 1, 193, 4, 9, 27, 1, 4, 9, 9, 23, 6, 4,
        213, 224, 80, 82, 73, 77, 17, 53, 26, 12, 57, 4, 0, 4, 59, 224, 77, 65, 84, 83, 17, 21, 86, 5, 55, 163, 224, 3,
        1, 0, 255, 9, 30, 127, 224, 1, 48, 4, 17, 2, 86, 30, 3, 1, 69, 33, 235, 45, 49, 69, 48, 49, 48, 52, 48, 48, 95,
        36, 36, 36, 112, 108, 97, 110, 116, 101, 114, 45, 99, 111, 110, 99, 114, 101, 116, 101, 51, 95, 70, 108, 111,
        114, 97, 50, 120, 50, 120, 53, 95, 90, 53, 83, 0, 65, 78, 3, 82, 73, 77, 96, 11, 151, 1, 0, 30, 12, 0, 224, 1,
        0, 38, 0, 159, 0, 61, 26, 49, 95, 48, 224, 80, 82, 79, 80, 36, 153, 4, 0, 27, 11, 82, 69, 71, 252,
    ];
    let refpack_stream = &raw[4..];
    assert!(is_compressed(refpack_stream));
    assert_eq!(decompressed_size(refpack_stream), Some(442));
    let result = decompress(refpack_stream).unwrap();
    assert_eq!(result.len(), 442);
    assert_eq!(&result[..4], b"3DMD");
}

#[test]
fn game_decoder_zero_fills_truncated_stream_without_stop() {
    // Declares 8 bytes, carries 4 literals and no stop command.
    let stream = [0x10, 0xFB, 0x00, 0x00, 0x08, 0xE0, 1, 2, 3, 4];
    assert!(decompress(&stream).is_err());
    assert_eq!(decompress_like_game(&stream).unwrap(), vec![1, 2, 3, 4, 0, 0, 0, 0]);
}

#[test]
fn game_decoder_back_reference_before_start_yields_zero() {
    // 2-byte command: no literals, offset 1, length 3 with an empty output.
    let stream = [0x10, 0xFB, 0x00, 0x00, 0x03, 0x00, 0x00, 0xFC];
    assert!(decompress(&stream).is_err());
    assert_eq!(decompress_like_game(&stream).unwrap(), vec![0, 0, 0]);
}

#[test]
fn game_decoder_decodes_11fb_header() {
    let stream =
        [0x11, 0xFB, 0x00, 0x00, 0x20, 0x00, 0x00, 0x08, 0xE1, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0xFC];
    assert_eq!(decompress(&stream).unwrap(), b"ABCDEFGH");
    assert_eq!(decompress_like_game(&stream).unwrap(), b"ABCDEFGH");
}

#[test]
fn game_decoder_rejects_bad_header() {
    assert!(decompress_like_game(&[0x12, 0xFB, 0, 0, 0, 0]).is_none());
    assert!(decompress_like_game(&[0x10, 0xFA, 0, 0, 0, 0xFC]).is_none());
}

#[test]
fn game_decoder_truncates_surplus_output() {
    let stream = [0x10, 0xFB, 0x00, 0x00, 0x04, 0xE1, 1, 2, 3, 4, 5, 6, 7, 8, 0xFC];
    assert_eq!(decompress_like_game(&stream).unwrap(), vec![1, 2, 3, 4]);
}

/// A stream declaring 8 bytes whose commands would expand to far more fails at the first command that crosses the
/// declared size. The stream is cut off without a stop command, so only a check inside the loop can report the
/// overflow (a post-loop check would never be reached and the error would be `InvalidData`).
#[test]
fn decompress_stops_when_output_exceeds_declared_size() {
    let mut stream = vec![0x10, 0xFB, 0, 0, 8];
    stream.extend_from_slice(&[0xE0, 1, 2, 3, 4]); // 4 literals
    for _ in 0..1000 {
        stream.extend_from_slice(&[0xCC, 0, 0, 0xFF]); // back-reference of 1028 bytes
    }
    assert_eq!(decompress(&stream), Err(RefPackError::OutputOverflow));
    let literals = [0x10, 0xFB, 0, 0, 2, 0xE0, 1, 2, 3, 4];
    assert_eq!(decompress(&literals), Err(RefPackError::OutputOverflow));
}

/// The error text the engine shows (in `persist::dbpf` read errors) is unchanged.
#[test]
fn error_messages_are_unchanged() {
    assert_eq!(RefPackError::InvalidMagic.to_string(), "not a RefPack stream (bad magic)");
    assert_eq!(RefPackError::InvalidData.to_string(), "corrupt RefPack data");
    assert_eq!(RefPackError::OutputOverflow.to_string(), "decompressed size exceeds declared length");
}
