use super::*;

#[test]
fn header_is_canonical_pcm16() {
    let h = wav_header(2, 44_100, 400);
    assert_eq!(&h[0..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 436);
    assert_eq!(u16::from_le_bytes(h[22..24].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(h[28..32].try_into().unwrap()), 176_400);
    assert_eq!(u16::from_le_bytes(h[32..34].try_into().unwrap()), 4);
    assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 400);
}

#[test]
fn frames_carry_the_remainder() {
    let mut owed = 0;
    // 33 ms at 44.1 kHz = 1455.3 frames: 1455, 1455, 1455, then the carried 0.9 adds one.
    let got: Vec<usize> = (0..4).map(|_| frames_for(33, &mut owed)).collect();
    assert_eq!(got, vec![1455, 1455, 1455, 1456]);
    assert_eq!(owed, 200);
}

#[test]
fn samples_clamp_and_round() {
    assert_eq!(to_i16(0.0), 0);
    assert_eq!(to_i16(2.0), 32767);
    assert_eq!(to_i16(-2.0), -32767);
    assert_eq!(to_i16(0.5), 16384);
}

#[test]
fn append_keeps_the_header_in_step_and_reopens_per_path() {
    let d = std::env::temp_dir().join(format!("av-test-pcm-{}", std::process::id()));
    let (a, b) = (d.join("a/pcm-mix.wav"), d.join("b/pcm-mix.wav"));
    append(&a, &[1, -1, 2, -2]).unwrap();
    append(&a, &[3, -3]).unwrap();
    append(&b, &[7, 7]).unwrap();
    let fa = std::fs::read(&a).unwrap();
    assert_eq!(fa.len(), 44 + 12);
    assert_eq!(u32::from_le_bytes(fa[40..44].try_into().unwrap()), 12);
    assert_eq!(i16::from_le_bytes([fa[52], fa[53]]), 3);
    let fb = std::fs::read(&b).unwrap();
    assert_eq!(u32::from_le_bytes(fb[40..44].try_into().unwrap()), 4);
    let _ = std::fs::remove_dir_all(&d);
}
