// Unit tests of `_SNDAEMSI_streamupdatestatus` (included into saemsstr.rs's test module).

use crate::globals::{SNDAEMS, SNDGS, sndaems as ga, sndgs};

/// A stream table with one stream (handle 7, data set, state `state`) and a player component
/// on it (request `rq`, queued request `q`).
fn stream_setup(state: u8, rq: i32, q: i32) -> (Snd, SndPtr, SndPtr) {
    let mut s = Snd::new();
    let t = s.alloc(0x20, "aems streams");
    let arr = s.alloc(16, "ptrs");
    let other = s.alloc(0x40, "other stream");
    s.wi32(other + 8, 3);
    let sp = s.alloc(0x40, "stream");
    s.wi32(sp + 8, 7);
    s.w64(sp + 0x10, 0x1234);
    s.w64(sp + 0x18, 0x5678);
    s.w8(sp + 0x38, state);
    s.w64(arr, other);
    s.w64(arr + 8, sp);
    s.wi32(t + 0xc, 2);
    s.w64(t + 0x18, arr);
    s.w64(SNDAEMS + ga::STREAMS, t);
    let c = s.alloc(0x58, "player");
    s.wi32(c + 0x34, 7);
    s.wi32(c + 0x2c, rq);
    s.wi32(c + 0x30, q);
    s.wi32(c + 0x20, 9);
    (s, sp, c)
}

#[test]
fn stream_status_purged_player_resets() {
    let (mut s, sp, c) = stream_setup(0, i32::MAX, 5);
    s.w64(c + 0x38, 1);
    sndaemsi_streamupdatestatus(&mut s, c);
    assert_eq!((s.ri32(c + 0x20), s.ri32(c + 0x24), s.ri32(c + 0x28), s.ri32(c + 0x2c)), (0, 0, 0, -1));
    assert_eq!((s.ri32(c + 0x34), s.r64(c + 0x38), s.ri32(c + 0x30)), (-1, 0, 5));
    assert_eq!((s.r8(sp + 0x38), s.r64(sp + 0x10), s.r64(sp + 0x18)), (0, 0, 0));
}

#[test]
fn stream_status_skips_unknown_empty_and_busy_streams() {
    let (mut s, sp, c) = stream_setup(1, i32::MAX, -1);
    sndaemsi_streamupdatestatus(&mut s, c);
    assert_eq!(s.ri32(c + 0x2c), -1, "state 1 does not block the purge reset");
    for st in [1u8, 2] {
        let (mut s, _, c) = stream_setup(st, 0x100, -1);
        sndaemsi_streamupdatestatus(&mut s, c);
        assert_eq!(s.ri32(c + 0x20), 9, "state {st}: no request status");
    }
    let (mut s2, _, c2) = stream_setup(0, i32::MAX, -1);
    s2.wi32(c2 + 0x34, 99);
    sndaemsi_streamupdatestatus(&mut s2, c2);
    assert_eq!(s2.ri32(c2 + 0x2c), i32::MAX, "no stream with that handle");
    let _ = sp;
    let (mut s3, sp3, c3) = stream_setup(0, i32::MAX, -1);
    s3.w64(sp3 + 0x10, 0);
    sndaemsi_streamupdatestatus(&mut s3, c3);
    assert_eq!(s3.ri32(c3 + 0x2c), i32::MAX, "a stream without data");
}

#[test]
fn stream_status_before_init_reads_inactive() {
    // `_SNDSTRM_requeststatus` before init clears the status (state 0): playing with no end,
    // no queued position.
    let (mut s, _, c) = stream_setup(0, 0x100, 0x200);
    s.w64(c + 0x38, 1);
    assert_eq!(s.r8(SNDGS + sndgs::INITED), 0);
    sndaemsi_streamupdatestatus(&mut s, c);
    assert_eq!((s.ri32(c + 0x20), s.ri32(c + 0x24), s.ri32(c + 0x28)), (1, i32::MAX, 0));
}
