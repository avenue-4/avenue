//! Corrupt, truncated and oddly sized input for the segment data sources: the XA ADPCM decoder
//! (records decoded in memory and through `SndSegmentDataSourceXA` over a DBPF segment), the
//! `UTalk` decoder and its data source, and the all-or-nothing record stream they read through.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use framework::cast::*;
use sound::gzsound::datasource::stream::RecordStream;
use sound::gzsound::datasource::utalk::{SndSegmentDataSourceUTalk, UTALK_MAGIC};
use sound::gzsound::datasource::utalk_codec::{self, F_OUT, UtalkState};
use sound::gzsound::datasource::xa::{self, SndSegmentDataSourceXA, XA_CHUNK, XaDecoder};
use sound::interfaces::*;
use sound::resources;

const TYPE_SOUND: u32 = 0x2026_960B;
const GROUP: u32 = 0x00AB_CDEF;

/// An XA record: "XA", 2 ignored bytes, the decoded size, a PCM wave format, then `frames`.
fn xa_record(channels: u16, frames: &[u8], decoded: u32) -> Vec<u8> {
    let mut r = b"XA\0\0".to_vec();
    r.extend_from_slice(&decoded.to_le_bytes());
    r.extend_from_slice(&1u16.to_le_bytes());
    r.extend_from_slice(&channels.to_le_bytes());
    r.extend_from_slice(&22050u32.to_le_bytes());
    r.extend_from_slice(&(22050 * 2 * u32::from(channels)).to_le_bytes());
    r.extend_from_slice(&channels.wrapping_mul(2).to_le_bytes());
    r.extend_from_slice(&16u16.to_le_bytes());
    r.extend_from_slice(frames);
    r
}

/// A `UTalk` record: 'UTM0', decoded size, format length, a 20-byte format, then the stream.
fn utalk_record(decoded: u32, format_len: u32, stream: &[u8]) -> Vec<u8> {
    let mut r = UTALK_MAGIC.to_le_bytes().to_vec();
    r.extend_from_slice(&decoded.to_le_bytes());
    r.extend_from_slice(&format_len.to_le_bytes());
    let mut fmt = [0u8; 20];
    fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
    fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
    fmt[4..8].copy_from_slice(&22050u32.to_le_bytes());
    fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
    r.extend_from_slice(&fmt);
    r.extend_from_slice(stream);
    r
}

fn samples(pcm: &[u8]) -> Vec<i16> {
    pcm.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

/// Writes `records` (instance → bytes) into a DBPF file and makes it this thread's only segment.
/// Returns the file, to be removed with [`drop_segments`].
fn install_records(tag: &str, records: &[(u32, Vec<u8>)]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("sound_codec_{tag}_{}.dat", std::process::id()));
    let mut cur = std::io::Cursor::new(Vec::new());
    let mut w = persist::DBPFWriter::new();
    for (instance, data) in records {
        let tgi = persist::dbpf::TGI { type_id: TYPE_SOUND, group_id: GROUP, instance_id: *instance };
        w.write_record(&mut cur, tgi, data).unwrap();
    }
    w.flush(&mut cur).unwrap();
    std::fs::write(&path, cur.into_inner()).unwrap();
    resources::reset();
    resources::add_dat_file(&path).unwrap();
    path
}

fn drop_segments(path: PathBuf) {
    resources::reset();
    let _ = std::fs::remove_file(path);
}

/// Runs `f` on its own thread and fails (instead of hanging the suite) when it does not finish.
fn bounded<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(10)).expect("did not terminate")
}

/// The pseudo-random compressed stream of `tests/utalk_codec.rs` (64 zero bytes of padding).
fn utalk_stream(seed: u32) -> Vec<u8> {
    let mut lcg: u32 = 0x5A17u32.wrapping_add(seed.wrapping_mul(7919));
    let mut v = Vec::with_capacity(65536 + 64);
    for _ in 0..65536 {
        lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
        v.push((lcg >> 24) as u8);
    }
    v.extend_from_slice(&[0u8; 64]);
    v
}

/// The 432 output floats of the decoder state, NaNs made canonical so equality is bit-exact.
fn frame_bits(st: &UtalkState) -> Vec<u32> {
    (0..432)
        .map(|k| {
            let v = st.f[F_OUT + k];
            if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() }
        })
        .collect()
}

// -- XA, in memory ------------------------------------------------------------------------------

/// Every header byte (filter nibbles 4..15 index past the 4-entry filter tables) decodes without
/// panicking, mono and stereo, and decoding is repeatable.
#[test]
fn xa_every_header_byte_decodes() {
    for h in 0..=255u8 {
        let mut mono = [0x5Au8; 30];
        mono[0] = h;
        mono[15] = h.rotate_left(4);
        let rec = xa_record(1, &mono, 2 * 56);
        let a = xa::decode_record(&rec).expect("mono decodes");
        assert_eq!(a.1.len(), 112);
        assert_eq!(xa::decode_record(&rec).unwrap().1, a.1, "header {h:#04x}");

        let mut stereo = [0xA5u8; 30];
        stereo[0] = h;
        stereo[1] = !h;
        let rec = xa_record(2, &stereo, 112);
        let b = xa::decode_record(&rec).expect("stereo decodes");
        assert_eq!(b.1.len(), 112, "header {h:#04x}");
    }
}

/// Filter index 4 reads `xafilter2f[4]` = `xafilter1f[0]` = 0 and `xafilter1f[4]` = row 0, nibble 0
/// of the shift table = 0: it decodes exactly like filter 0.
#[test]
fn xa_filter_4_reads_the_following_zeros_and_matches_filter_0() {
    let decode = |hdr: u8| {
        let mut f = [0u8; 15];
        f[0] = hdr;
        for (k, b) in f.iter_mut().enumerate().skip(1) {
            *b = k.trunc::<u8>().wrapping_mul(37);
        }
        xa::decode_record(&xa_record(1, &f, 56)).unwrap().1
    };
    for row in 0..16u8 {
        assert_eq!(decode(0x40 | row), decode(row), "row {row}");
    }
}

/// The predictor (s1, s2) carries from one frame into the next.
#[test]
fn xa_predictor_carries_across_frames() {
    // Frame 1: filter 0, row 0, last data byte 0x11 → its last two samples are 4096.
    // Frame 2: filter 1 (c1 = 0.9375, c2 = 0), zero data → decays from 4096.
    let mut chunk = [0u8; 30];
    chunk[14] = 0x11;
    chunk[15] = 0x10;
    let mut dec = XaDecoder { chunk_pos: 0, ..XaDecoder::default() };
    dec.chunk[..30].copy_from_slice(&chunk);
    dec.decode_mono_frame();
    let f1 = samples(&dec.frame[..56]);
    assert_eq!((f1[26], f1[27]), (4096, 4096));
    dec.decode_mono_frame();
    let f2 = samples(&dec.frame[..56]);
    assert_eq!(f2[0], 3840, "0.9375 · 4096");
    assert_eq!(f2[1], 3600, "0.9375 · 3840");
    assert!(f2.windows(2).all(|w| w[1] <= w[0]), "monotonic decay: {f2:?}");

    // The same second frame on a fresh decoder is silent.
    let mut fresh = XaDecoder { chunk_pos: 0, ..XaDecoder::default() };
    fresh.chunk[0] = 0x10;
    fresh.decode_mono_frame();
    assert!(samples(&fresh.frame[..56]).iter().all(|&s| s == 0));
}

/// Output samples wrap to 16 bits instead of saturating.
#[test]
fn xa_samples_wrap_instead_of_saturating() {
    // Filter 1, row 0, every nibble 7 (+28672): 28672, then 0.9375 · 28672 + 28672 = 55552.
    let mut f = [0x77u8; 15];
    f[0] = 0x10;
    let pcm = samples(&xa::decode_record(&xa_record(1, &f, 56)).unwrap().1);
    assert_eq!(pcm[0], 28672);
    assert_eq!(pcm[1], i16::try_from(55552 - 65536).unwrap());
    assert!(pcm.iter().any(|&s| s < 0), "wrapped values go negative: {pcm:?}");
}

/// Stereo frames interleave left and right, each channel with its own header.
#[test]
fn xa_stereo_channels_use_their_own_headers() {
    let mut f = [0u8; 30];
    f[0] = 0x00; // left: row 0 (nibble 1 → 4096)
    f[1] = 0x04; // right: row 4 (nibble 1 → 256)
    f[2] = 0x10;
    f[3] = 0x10;
    let pcm = samples(&xa::decode_record(&xa_record(2, &f, 112)).unwrap().1);
    assert_eq!(&pcm[..4], &[4096, 256, 0, 0]);
    assert!(pcm[4..].iter().all(|&s| s == 0));
}

/// Channel counts other than 1 and 2 decode nothing: the buffer stays zero but the full size is
/// reported.
#[test]
fn xa_unsupported_channel_counts_decode_nothing() {
    for ch in [0u16, 3, 6, u16::MAX] {
        let rec = xa_record(ch, &[0x77; 90], 112);
        let (wave, pcm, n) = xa::decode_record(&rec).expect("parses");
        assert_eq!(wave.channels, ch);
        assert_eq!((pcm.len(), n), (112, 112));
        assert!(pcm.iter().all(|&b| b == 0), "channels {ch}");
    }
}

/// A zero decoded size gives an empty buffer; the size bound is payload × 8, inclusive.
#[test]
fn xa_size_bounds() {
    let (_, pcm, n) = xa::decode_record(&xa_record(1, &[], 0)).expect("empty decodes");
    assert!(pcm.is_empty());
    assert_eq!(n, 0);
    for payload in [1usize, 15, 100] {
        let frames = vec![0u8; payload];
        let limit = (payload * 8).trunc::<u32>();
        assert!(xa::decode_record(&xa_record(1, &frames, limit)).is_some(), "{payload}");
        assert!(xa::decode_record(&xa_record(1, &frames, limit + 1)).is_none(), "{payload}");
    }
}

/// A frame decoded from a short last chunk takes its data bytes from the previous chunk.
#[test]
fn xa_short_last_chunk_reuses_the_previous_chunk_bytes() {
    let mut payload = vec![0u8; XA_CHUNK + 1];
    payload[1] = 0x10; // frame 0: first sample 4096
    let decoded = (257 * 56).trunc::<u32>();
    let pcm = samples(&xa::decode_record(&xa_record(1, &payload, decoded)).unwrap().1);
    assert_eq!(pcm[0], 4096);
    assert!(pcm[255 * 28..256 * 28].iter().all(|&s| s == 0), "frame 255 is silent");
    // Frame 256: header 0x00 from the 1-byte refill, data byte 0x10 left over from frame 0.
    assert_eq!(pcm[256 * 28], 4096);
}

/// Once the payload is used up, the refills read 0 bytes and the last chunk plays again.
#[test]
fn xa_an_exhausted_stream_replays_the_last_chunk() {
    let mut payload = vec![0u8; XA_CHUNK];
    for (k, b) in payload.iter_mut().enumerate() {
        // Filter 0 everywhere (no history), varying data.
        *b = if k % 15 == 0 { (k / 15 % 13).trunc::<u8>() } else { k.trunc::<u8>().wrapping_mul(29) };
    }
    let decoded = (XA_CHUNK * 8).trunc::<u32>();
    let pcm = xa::decode_record(&xa_record(1, &payload, decoded)).unwrap().1;
    let chunk_pcm = 256 * 56;
    assert_eq!(pcm.len(), decoded as usize);
    assert_eq!(&pcm[chunk_pcm..2 * chunk_pcm], &pcm[..chunk_pcm]);
}

// -- XA, through the data source ------------------------------------------------------------

/// Open reports a bad header (3) or a failed read (4); a missing record just fails.
#[test]
fn xa_source_open_error_codes() {
    let mut bad_magic = xa_record(1, &[0; 15], 56);
    bad_magic[1] = b'B';
    let mut bad_tag = xa_record(1, &[0; 15], 56);
    bad_tag[8] = 2;
    let path = install_records(
        "xa_open",
        &[(1, bad_magic), (2, bad_tag), (3, b"XA\0\0\x38\0".to_vec()), (4, xa_record(1, &[0; 15], 56)[..20].to_vec())],
    );
    for (instance, code) in [(1u32, 3u32), (2, 3), (3, 4), (4, 4), (99, 0)] {
        let src = SndSegmentDataSourceXA::new(TYPE_SOUND, GROUP, instance);
        assert!(!src.open(), "instance {instance}");
        assert!(!src.is_open());
        assert_eq!(src.error_code(), code, "instance {instance}");
        assert!(!src.data_is_valid());
    }
    drop_segments(path);
}

/// Reading a record in odd-sized pieces gives the same bytes as one whole read.
#[test]
fn xa_source_piecewise_reads_match_a_whole_read() {
    let mut frames = vec![0u8; 15 * 5];
    for (k, b) in frames.iter_mut().enumerate() {
        *b = if k % 15 == 0 { 0x13 } else { k.trunc::<u8>().wrapping_mul(53) };
    }
    let rec = xa_record(1, &frames, 5 * 56);
    let (_, whole, _) = xa::decode_record(&rec).unwrap();
    let path = install_records("xa_pieces", &[(7, rec)]);
    for piece in [1usize, 3, 7, 55, 57, 113] {
        let src = SndSegmentDataSourceXA::new(TYPE_SOUND, GROUP, 7);
        assert!(src.open());
        let mut got = Vec::new();
        loop {
            let mut buf = vec![0u8; piece];
            let n = src.read_part(&mut buf);
            assert!((0..=piece.trunc::<i32>()).contains(&n), "piece {piece}: {n}");
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n.wrap::<usize>()]);
        }
        assert_eq!(got, whole, "piece {piece}");
        assert_eq!(src.get_position() as usize, whole.len());
        src.close();
    }
    drop_segments(path);
}

/// Open does not reset the predictor: reading a record a second time starts from the state the
/// first read left.
#[test]
fn xa_source_reopen_keeps_the_predictor_state() {
    let mut f = [0x11u8; 15];
    f[0] = 0x10; // filter 1: depends on the previous samples
    let rec = xa_record(1, &f, 56);
    let path = install_records("xa_reopen", &[(8, rec)]);
    let src = SndSegmentDataSourceXA::new(TYPE_SOUND, GROUP, 8);
    assert!(src.open());
    let mut a = [0u8; 56];
    assert_eq!(src.read_part(&mut a), 56);
    assert!(src.read_reset());
    let mut b = [0u8; 56];
    assert_eq!(src.read_part(&mut b), 56);
    assert_ne!(a, b, "the second pass starts from the first pass's final predictor");
    drop_segments(path);
}

/// Lock takes the declared size before its own Open, so a fresh source locks 0 bytes; once an
/// earlier Open has read a header promising more than the record holds, Lock fails without
/// allocating that size.
#[test]
fn xa_source_lock_with_an_oversized_header_fails() {
    let path =
        install_records("xa_lock", &[(9, xa_record(1, &[0; 15], 0xFFFF_FFF0)), (10, xa_record(1, &[0; 30], 16))]);
    let src = SndSegmentDataSourceXA::new(TYPE_SOUND, GROUP, 9);
    assert!(src.lock().expect("size 0 before the first Open").is_empty());
    assert!(!src.is_locked());
    assert!(src.open());
    assert_eq!(src.get_data_size(), 0xFFFF_FFF0);
    src.close();
    assert!(src.lock().is_none());
    assert!(!src.is_locked());
    // A plausible size: Lock reads the raw bytes, then its own Close unlocks and frees the
    // buffer, so it "succeeds" with an empty buffer and leaves nothing locked.
    let src = SndSegmentDataSourceXA::new(TYPE_SOUND, GROUP, 10);
    assert!(src.open());
    src.close();
    let buf = src.lock().expect("lock succeeds");
    assert!(buf.is_empty());
    assert!(!src.is_locked());
    drop_segments(path);
}

/// Reads at or past the declared end write nothing.
#[test]
fn xa_source_reads_past_the_end_write_nothing() {
    let path = install_records("xa_end", &[(11, xa_record(1, &[0x22; 15], 56))]);
    let src = SndSegmentDataSourceXA::new(TYPE_SOUND, GROUP, 11);
    assert!(src.open());
    let mut all = [0u8; 56];
    assert_eq!(src.read_part(&mut all), 56);
    let mut more = [0xEEu8; 16];
    assert_eq!(src.read_part(&mut more), 0);
    assert!(more.iter().all(|&b| b == 0xEE));
    src.set_position(100);
    let n = src.read_part(&mut more);
    assert!(n < 0, "past the end: {n}");
    assert!(more.iter().all(|&b| b == 0xEE));
    drop_segments(path);
}

// -- UTalk --------------------------------------------------------------------------------------

/// An empty compressed stream reads as zero bits: every frame is exact silence.
#[test]
fn utalk_an_empty_stream_decodes_to_silence() {
    let mut st = UtalkState::default();
    utalk_codec::utalkinit(&[], &mut st);
    for _ in 0..5 {
        utalk_codec::utalkdecode(&mut st);
        assert!(frame_bits(&st).iter().all(|&b| b == 12_582_912f32.to_bits()));
    }
    assert!(st.ptr > 1, "the reader moved past the end of the empty buffer");
}

/// Bytes past the end of a truncated stream read as 0, so a truncated stream decodes exactly like
/// the same prefix padded with zeros.
#[test]
fn utalk_a_truncated_stream_decodes_like_zero_padding() {
    let full = utalk_stream(3);
    for cut in [0usize, 1, 5, 40, 200, 1000] {
        let short = &full[..cut];
        let mut padded = short.to_vec();
        padded.extend(std::iter::repeat_n(0u8, 4096));
        let (mut a, mut b) = (UtalkState::default(), UtalkState::default());
        utalk_codec::utalkinit(short, &mut a);
        utalk_codec::utalkinit(&padded, &mut b);
        for frame in 0..6 {
            utalk_codec::utalkdecode(&mut a);
            utalk_codec::utalkdecode(&mut b);
            assert_eq!(frame_bits(&a), frame_bits(&b), "cut {cut} frame {frame}");
        }
    }
}

/// An odd destination length is served as the even length below it: the original's stop test
/// only matches even byte offsets, so an odd length never stopped (it ran until a sample left the
/// 16-bit range, forever on silence). The last byte is zeroed.
#[test]
fn utalk_odd_read_lengths_terminate() {
    let results = bounded(|| {
        let mut out = Vec::new();
        for len in [1usize, 3, 865, 1001] {
            let src = SndSegmentDataSourceUTalk::new(TYPE_SOUND, 1, 2);
            src.install_stream_for_test(&[0u8; 256]);
            let mut buf = vec![0xABu8; len];
            let n = src.read_part(&mut buf);
            out.push((len, n, buf.iter().all(|&b| b == 0)));
        }
        out
    });
    for (len, n, silent) in results {
        assert_eq!(n, (len & !1).trunc::<i32>(), "length {len}");
        assert!(silent, "length {len}: silence and a zeroed last byte");
    }
}

/// An odd read of a real stream gives the bytes of the even read one byte shorter.
#[test]
fn utalk_odd_read_matches_the_even_prefix() {
    let results = bounded(|| {
        let mut out = Vec::new();
        for seed in 0..6u32 {
            for len in [3usize, 865, 1729] {
                let odd = SndSegmentDataSourceUTalk::new(TYPE_SOUND, 1, 2);
                odd.install_stream_for_test(&utalk_stream(seed));
                let mut a = vec![0xABu8; len];
                let na = odd.read_part(&mut a);
                let even = SndSegmentDataSourceUTalk::new(TYPE_SOUND, 1, 2);
                even.install_stream_for_test(&utalk_stream(seed));
                let mut b = vec![0xABu8; len - 1];
                let nb = even.read_part(&mut b);
                out.push((seed, len, na == nb, a[..len - 1] == b[..], a[len - 1] == 0));
            }
        }
        out
    });
    for (seed, len, same_n, same_bytes, last_zero) in results {
        assert!(same_n && same_bytes && last_zero, "seed {seed} length {len}");
    }
}

/// After a sample leaves the 16-bit range, every later read zeroes the destination and reports 0.
#[test]
fn utalk_after_the_end_flag_reads_are_silent_and_empty() {
    let mut ended = 0;
    for seed in 0..40u32 {
        let src = SndSegmentDataSourceUTalk::new(TYPE_SOUND, 1, 2);
        src.install_stream_for_test(&utalk_stream(seed));
        let mut buf = vec![0u8; 864 * 4];
        src.read_part(&mut buf);
        if !src.ended_flag() {
            continue;
        }
        ended += 1;
        let mut again = vec![0xABu8; 864];
        assert_eq!(src.read_part(&mut again), 0, "seed {seed}");
        assert!(again.iter().all(|&b| b == 0), "seed {seed}");
    }
    assert!(ended > 0, "no pseudo-random stream overflowed");
}

/// A record whose format length is not 20 fails to open but leaves the decoded size it read; a
/// record cut inside its format, or with another magic, fails too.
#[test]
fn utalk_source_rejects_bad_headers() {
    let path = install_records(
        "utalk_hdr",
        &[
            (1, utalk_record(1234, 16, &[0; 64])),
            (2, utalk_record(1234, 20, &[0; 64])[..20].to_vec()),
            (3, {
                let mut r = utalk_record(1234, 20, &[0; 64]);
                r[0] ^= 0xFF;
                r
            }),
        ],
    );
    let src = SndSegmentDataSourceUTalk::new(TYPE_SOUND, GROUP, 1);
    assert!(!src.open());
    assert_eq!(src.get_data_size(), 1234, "the size was stored before the format check failed");
    assert!(!src.is_open());
    for instance in [2u32, 3] {
        let src = SndSegmentDataSourceUTalk::new(TYPE_SOUND, GROUP, instance);
        assert!(!src.open(), "instance {instance}");
        assert!(!src.data_is_valid(), "instance {instance}");
    }
    drop_segments(path);
}

/// A record that is only a header has no compressed bytes: Open reports failure but leaves the
/// (empty) stream installed, and reads from it are silence.
#[test]
fn utalk_source_header_only_record_reads_silence() {
    let path = install_records("utalk_empty", &[(4, utalk_record(864, 20, &[]))]);
    let src = SndSegmentDataSourceUTalk::new(TYPE_SOUND, GROUP, 4);
    assert!(!src.open());
    assert!(src.is_open());
    assert_eq!(src.get_data_size(), 864);
    let mut buf = vec![0xABu8; 864];
    assert_eq!(src.read_part(&mut buf), 864);
    assert!(buf.iter().all(|&b| b == 0));
    assert_eq!(src.get_wave_format().samples_per_sec, 22050);
    drop_segments(path);
}

// -- record stream ----------------------------------------------------------------------------

/// Reads are all-or-nothing: a read past the end fails, copies nothing and does not move.
#[test]
fn record_stream_reads_are_all_or_nothing() {
    let mut s = RecordStream::from_bytes(vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(s.get_u32(), Some(0x0403_0201));
    let mut dst = [0xEEu8; 4];
    assert!(!s.get_void(&mut dst));
    assert_eq!(dst, [0xEE; 4]);
    assert_eq!((s.position(), s.remaining()), (4, 2));
    assert_eq!(s.get_u32(), None);
    assert_eq!(s.position(), 4);
    let mut two = [0u8; 2];
    assert!(s.get_void(&mut two));
    assert_eq!(two, [5, 6]);
    assert!(s.get_void(&mut []), "an empty read at the end succeeds");
    assert_eq!((s.position(), s.remaining(), s.size()), (6, 0, 6));
}
