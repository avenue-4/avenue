//! XA ADPCM decoding: hand-built records with known output, plus structural
//! checks on every XA record of `Sound.dat` when a game install is present
//! (the sample-level reference for those is `xa_vs_ffmpeg.rs`).

use sound::gzsound::datasource::xa;
use sound::testdata;

/// Builds an XA record: "XA", 2 ignored bytes, decoded size, then a PCM
/// wave format (tag 1) and the compressed frames.
fn record(channels: u16, rate: u32, frames: &[u8], decoded: u32) -> Vec<u8> {
    let mut r = b"XA\0\0".to_vec();
    r.extend_from_slice(&decoded.to_le_bytes());
    r.extend_from_slice(&1u16.to_le_bytes());
    r.extend_from_slice(&channels.to_le_bytes());
    r.extend_from_slice(&rate.to_le_bytes());
    r.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
    r.extend_from_slice(&(2 * channels).to_le_bytes());
    r.extend_from_slice(&16u16.to_le_bytes());
    r.extend_from_slice(frames);
    r
}

fn samples(pcm: &[u8]) -> Vec<i16> {
    pcm.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

#[test]
fn silent_mono_frames_decode_to_silence() {
    // Two frames of 15 bytes (header + 14 data bytes), 28 samples each.
    let rec = record(1, 22050, &[0u8; 30], 2 * 28 * 2);
    let (wave, pcm, n) = xa::decode_record(&rec).expect("decodes");
    assert_eq!((wave.channels, wave.samples_per_sec, wave.bits_per_sample), (1, 22050, 16));
    assert_eq!(pcm.len(), 112);
    assert_eq!(n, 112);
    assert!(pcm.iter().all(|&b| b == 0));
}

#[test]
fn silent_stereo_frame_decodes_to_silence() {
    // One frame of 30 bytes: two headers and 14 left/right byte pairs = 28 samples per channel.
    let rec = record(2, 11025, &[0u8; 30], 28 * 2 * 2);
    let (wave, pcm, n) = xa::decode_record(&rec).expect("decodes");
    assert_eq!(wave.channels, 2);
    assert_eq!(pcm.len(), 112);
    assert_eq!(n, 112);
    assert!(pcm.iter().all(|&b| b == 0));
}

#[test]
fn nonzero_data_with_filter_zero_is_scaled_by_the_shift() {
    // Header 0x0S: filter 0 (no history), shift row S. The first data byte holds
    // two nibbles, which become the first two samples.
    let decode = |shift: u8| {
        let mut frame = [0u8; 15];
        frame[0] = shift;
        frame[1] = 0x10;
        let rec = record(1, 22050, &frame, 28 * 2);
        samples(&xa::decode_record(&rec).unwrap().1)
    };
    let low = decode(0);
    let high = decode(4);
    assert_eq!(low.len(), 28);
    // Row S scales the nibble by 2^(12 - S): nibble 1 gives 4096 and 256.
    assert_eq!(low[0], 4096);
    assert_eq!(high[0], 256);
    // The low nibble of the first data byte is 0.
    assert_eq!(low[1], 0);
    // Decoding is deterministic.
    assert_eq!(decode(4), high);
}

#[test]
fn malformed_records_are_rejected() {
    assert!(xa::decode_record(&[]).is_none());
    assert!(xa::decode_record(b"XA").is_none());
    let mut bad_magic = record(1, 22050, &[0u8; 15], 56);
    bad_magic[0] = b'Y';
    assert!(xa::decode_record(&bad_magic).is_none());
    let mut bad_tag = record(1, 22050, &[0u8; 15], 56);
    bad_tag[8] = 2;
    assert!(xa::decode_record(&bad_tag).is_none());
}

#[test]
fn every_xa_record_of_the_game_decodes() {
    let Some(path) = testdata::game_file("Sound.dat") else {
        testdata::skip("Sound.dat");
        return;
    };
    let mut r = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
    let dbpf = persist::DBPF::read(&mut r).unwrap();
    let mut checked = 0;
    for e in dbpf.entries.iter().filter(|e| e.tgi.type_id == 0x2026_960B) {
        let data = dbpf.read_entry(&mut r, e).unwrap();
        if &data[..2] != b"XA" {
            continue;
        }
        let declared = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let (wave, pcm, _) = xa::decode_record(&data).expect("decodes");
        assert_eq!(pcm.len(), declared, "{:08x?}", e.tgi);
        assert_eq!(wave.bits_per_sample, 16);
        assert!(wave.channels == 1 || wave.channels == 2);
        checked += 1;
    }
    assert!(checked > 0);
}
