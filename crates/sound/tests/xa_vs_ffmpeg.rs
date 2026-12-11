//! The game's XA decoder (bit-exact with the original, see `xa_decoder.rs`)
//! compared with `FFmpeg`'s `ADPCM_EA_MAXIS_XA` decoder (libavcodec/adpcm.c,
//! ported verbatim below as the reference), on every XA record of
//! Sound.dat.
//!
//! Expected differences, all explained by the arithmetic:
//! - `FFmpeg` works in integers: coefficients scaled by 256, the nibble
//!   shifted by `20 - range`, `(x + 0x80) >> 8` rounding, and the state is
//!   clipped to int16 before it feeds the predictor.
//! - The game's decoder works in single-precision floats, keeps the unclipped float state,
//!   and rounds to nearest-even only for output, wrapping instead of
//!   clipping (the float magic-number store).
//!   So samples differ by ±1 LSB where the two roundings disagree, the
//!   difference then propagates through the predictor, and they diverge
//!   more around clipping, where `FFmpeg` saturates and the game wraps.

use framework::cast::*;
use sound::gzsound::datasource::xa;
use sound::testdata;

/// libavcodec/adpcm.c `ea_adpcm_table`.
const EA_ADPCM_TABLE: [i32; 20] = [0, 240, 460, 392, 0, 0, -208, -220, 0, 1, 3, 4, 7, 8, 10, 11, 0, -1, -3, -4];

fn sign_extend4(v: i32) -> i32 {
    ((v & 0xF) << 28) >> 28
}

/// `CASE(ADPCM_EA_MAXIS_XA)` of `adpcm_decode_frame`, frame by frame.
fn ffmpeg_maxis_xa(frame_bytes: &[u8], channels: usize) -> Vec<i16> {
    let mut s1 = [0i32; 2];
    let mut s2 = [0i32; 2];
    let mut out = Vec::new();
    let block = 15 * channels;
    for frame in frame_bytes.chunks_exact(block) {
        let mut coeff = [[0i32; 2]; 2];
        let mut shift = [0i32; 2];
        let mut p = 0;
        for ch in 0..channels {
            let byte = i32::from(frame[p]);
            p += 1;
            for i in 0..2 {
                coeff[ch][i] = EA_ADPCM_TABLE[((byte >> 4) + 4 * i.trunc::<i32>()).wrap::<usize>()];
            }
            shift[ch] = 20 - (byte & 0x0F);
        }
        for _ in 0..14 {
            let mut byte = [0i32; 2];
            byte[0] = i32::from(frame[p]);
            p += 1;
            if channels == 2 {
                byte[1] = i32::from(frame[p]);
                p += 1;
            }
            for i in [4, 0] {
                for ch in 0..channels {
                    let mut sample =
                        sign_extend4(byte[ch] >> i).wrapping_mul(1i32.wrapping_shl(shift[ch].cast_unsigned()));
                    sample = (sample + s1[ch] * coeff[ch][0] + s2[ch] * coeff[ch][1] + 0x80) >> 8;
                    s2[ch] = s1[ch];
                    s1[ch] = sample.clamp(-32768, 32767);
                    out.push(s1[ch].trunc::<i16>());
                }
            }
        }
    }
    out
}

#[test]
fn compare_with_ffmpeg_reference() {
    let Some(path) = testdata::game_file("Sound.dat") else {
        testdata::skip("Sound.dat");
        return;
    };
    let mut r = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
    let dbpf = persist::DBPF::read(&mut r).unwrap();
    let (mut total, mut equal, mut off_by_one, mut larger, mut records, mut identical_records) =
        (0u64, 0u64, 0u64, 0u64, 0, 0);
    let mut max_diff = 0i32;
    let (mut sig_energy, mut diff_energy, mut wraps, mut within_8) = (0f64, 0f64, 0u64, 0u64);
    let mut first_diff_hist = [0u64; 4];
    for e in dbpf.entries.iter().filter(|e| e.tgi.type_id == 0x2026960B) {
        let data = dbpf.read_entry(&mut r, e).unwrap();
        if &data[..2] != b"XA" {
            continue;
        }
        let (wave, pcm, _) = xa::decode_record(&data).unwrap();
        let ours: Vec<i16> = pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let theirs = ffmpeg_maxis_xa(&data[24..], wave.channels as usize);
        let n = ours.len().min(theirs.len());
        assert!(theirs.len() + 28 * wave.channels as usize >= ours.len(), "same frame count");
        let mut rec_equal = true;
        let mut first = true;
        for k in 0..n {
            let d = (i32::from(ours[k]) - i32::from(theirs[k])).abs();
            total += 1;
            sig_energy += f64::from(theirs[k]).powi(2);
            diff_energy += f64::from(d).powi(2);
            if d > 32768 {
                wraps += 1;
            }
            if d <= 8 {
                within_8 += 1;
            }
            match d {
                0 => equal += 1,
                1 => off_by_one += 1,
                _ => larger += 1,
            }
            if d != 0 {
                rec_equal = false;
                if first {
                    first_diff_hist[(d.wrap::<usize>()).min(3)] += 1;
                    first = false;
                }
            }
            max_diff = max_diff.max(d);
        }
        records += 1;
        if rec_equal {
            identical_records += 1;
        }
    }
    eprintln!(
        "{records} records, {total} samples: {equal} equal ({:.3}%), {off_by_one} off by 1, {larger} off by more (max {max_diff}); \
         {identical_records} records identical; first difference per record: {first_diff_hist:?} (1, 2, ≥3 LSB)",
        100.0 * equal.to_f64_lossy() / total.to_f64_lossy()
    );
    let snr = 10.0 * (sig_energy / diff_energy.max(1.0)).log10();
    eprintln!(
        "within 8 LSB: {:.3}%; differences > 32768 (game wraps, FFmpeg clips): {wraps}; SNR of the difference: {snr:.1} dB",
        100.0 * within_8.to_f64_lossy() / total.to_f64_lossy()
    );
    assert_eq!(records, 1587);
    // The first difference in a record always comes from a rounding
    // disagreement (1 LSB), never from a different algorithm.
    assert_eq!(first_diff_hist[2] + first_diff_hist[3], 0, "first divergences are ±1");
}
