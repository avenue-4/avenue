use super::*;

/// The maximum compressed output size for an input of `a2` bytes is `a2 * 5 * 3 / 10 + 1024`.
#[test]
fn max_length() {
    let c = FastCompression3::new();
    assert_eq!(c.get_max_length_required_for_compressed_data(0), 1024);
    assert_eq!(c.get_max_length_required_for_compressed_data(1000), 2524);
}

/// Round-trip test for `CompressData` and `DecompressData`, and a check of the compressed header layout: a u32 length, then the bytes 0x10 0xfb, then a 3-byte big-endian size.
#[test]
fn round_trip_and_header() {
    let c = FastCompression3::new();
    let src: Vec<u8> = (0..5000u32).map(|i| (i % 37) as u8).collect();
    let mut dst = vec![0u8; c.get_max_length_required_for_compressed_data(5000) as usize];
    let mut n = 0;
    assert!(c.compress_data(&src, &mut dst, &mut n));
    assert_eq!(c.get_length_of_compressed_data(&dst), n);
    assert_eq!(&dst[4..6], &[0x10, 0xfb]);
    assert_eq!(c.get_length_of_decompressed_data(&dst), 5000);
    assert!(c.validate_compressed_data(&dst, n));
    let mut out = vec![0u8; 5000];
    let mut m = 0;
    assert!(c.decompress_data(&dst[..n as usize], &mut out, &mut m));
    assert_eq!(m, 5000);
    assert_eq!(out, src);
}

/// The interface lookup accepts the IID 0x8359908e (returning 1) and refuses any other IID.
#[test]
fn query_faces() {
    use framework::object::RoleLookup;
    assert_eq!(FastCompression3::interface_ids(), &[1, IID_IGZ_COMPRESSOR]);
    let c = FastCompression3::new();
    assert!(c.role::<dyn Object>().is_some());
    assert!(c.role::<dyn Compressor>().is_some());
    assert!(c.clone().by_id(0x1234_5678).is_none());
    assert!(c.clone().by_id(0x456b_8f1d).is_none());
}
