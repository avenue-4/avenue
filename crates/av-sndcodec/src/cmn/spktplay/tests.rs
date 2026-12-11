use super::*;
use std::sync::Mutex;

static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn on_buf(_: &mut Snd, v: u64, u: u64) -> u64 {
    LOG.lock().unwrap().push(format!("buf {v:#x} {u:#x}"));
    0
}
fn on_frames(s: &mut Snd, pl: i32, n: i32, u: u64) -> u64 {
    LOG.lock().unwrap().push(format!("frames {pl} {n} {u:#x}"));
    // a callback that queues another one: flush picks it up (count re-read)
    if n == 7 {
        push_callback(s, 0, pl, None, 8);
    }
    0
}

fn setup() -> (Snd, SndPtr) {
    let mut s = Snd::new();
    s.w8(SNDGS + sndgs::INITED, 1);
    let p = s.alloc(0x74 + 40 * 4, "player");
    s.w64(SNDPPS + 0x608 + 8 * 2, p);
    s.wi16(p + 0x18, 4);
    (s, p)
}

#[test]
fn get_ring_and_callbacks() {
    PKT_BUFFER.register(0x7000_0001, on_buf);
    PKT_FRAMES.register(0x7000_0002, on_frames);
    let (mut s, p) = setup();
    s.w64(p + 0x30, 0x7000_0001);
    s.w64(p + 0x38, 0x7000_0002);
    s.w64(p + 0x40, 0xabc);
    // two frames on channel 0 (the driving channel), at ring slots 3 and 0
    s.wi16(p + 8, 3);
    s.wi16(p + 0x10, 2);
    s.wi16(p + 0x1c, 3);
    s.wi32(p + 0x20, 30);
    s.wi32(frame(p, 3), (0x8000_0000u32 | 0xa).cast_signed());
    s.w64(frame(p, 3) + 4, 0x1111);
    s.wi32(frame(p, 0), 20);
    s.w64(frame(p, 0) + 4, 0);
    let (sz, fl) = (s.alloc(4, "sz"), s.alloc(4, "fl"));
    assert_eq!(sndpktplayi_get(&mut s, 2, 0, sz, fl), 0x1111);
    assert_eq!((s.ri32(sz), s.ri32(fl)), (10, -1));
    assert_eq!((s.ri16(p + 8), s.ri16(p + 0x10), s.ri32(p + 0x20), s.ri32(p + 0x24)), (0, 1, 20, 10));
    assert_eq!(s.ri32(SNDPPS), 0, "cursor == read index: no buffer callback");
    // second frame: the cursor (3) now lags the read index (0): buffer 3 completes
    assert_eq!(sndpktplayi_get(&mut s, 2, 0, sz, fl), 0xffff_ffff);
    assert_eq!((s.ri32(sz), s.ri32(fl), s.ri16(p + 0x1c)), (20, 0, 0));
    assert_eq!((s.ri32(SNDPPS), s.r16(SNDPPS + 8), s.r16(SNDPPS + 0xa), s.r64(SNDPPS + 0x10)), (1, 1, 2, 0x1111));
    // empty channel, read index 1 vs cursor 0: completes buffer 0, then returns 0
    assert_eq!(sndpktplayi_get(&mut s, 2, 0, sz, fl), 0);
    assert_eq!((s.ri32(SNDPPS), s.ri16(p + 0x1c)), (2, 1));
    // a non-driving channel only consumes
    s.wi16(p + 0x10 + 2, 1);
    s.wi16(p + 8 + 2, 2);
    s.wi32(frame(p, 2), 5);
    s.w64(frame(p, 2) + 4 + 8, 0x2222);
    assert_eq!(sndpktplayi_get(&mut s, 2, 1, sz, fl), 0x2222);
    assert_eq!((s.ri32(p + 0x20), s.ri32(p + 0x24), s.ri16(p + 8 + 2)), (0, 30, 3));
    sndpktplayi_freeframes(&mut s, 2, 1, 4);
    assert_eq!(s.ri32(p + 0x24), 30, "other channel: ignored");
    sndpktplayi_freeframes(&mut s, 2, 0, 7);
    assert_eq!((s.ri32(p + 0x24), s.ri32(SNDPPS)), (23, 3));
    assert_eq!(sndpktplay_framesoutstanding(&s, 2), 23);
    LOG.lock().unwrap().clear();
    sndpktplayi_flushcallbackdata(&mut s);
    assert_eq!(s.ri32(SNDPPS), 0);
    let log = std::mem::take(&mut *LOG.lock().unwrap());
    assert_eq!(log, vec!["buf 0x1111 0xabc", "buf 0x0 0xabc", "frames 2 7 0xabc", "frames 2 8 0xabc"]);
}

#[test]
fn submitting_flag_and_not_inited() {
    let (mut s, p) = setup();
    let (sz, fl) = (s.alloc(4, "sz"), s.alloc(4, "fl"));
    s.wi16(p + 8, 1);
    s.w8(p + 0x1b, 1);
    assert_eq!(sndpktplayi_get(&mut s, 2, 0, sz, fl), 0);
    assert_eq!(s.ri16(p + 0x1c), 0, "submitting: no completion");
    // the last queued frame of the driving channel clears the flag
    s.wi16(p + 0x10, 1);
    s.wi16(p + 0x1c, 1);
    sndpktplayi_get(&mut s, 2, 0, sz, fl);
    assert_eq!(s.r8(p + 0x1b), 0);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sndpktplay_framesoutstanding(&s, 2), -10);
    assert_eq!(sndpktplay_stop(&mut s, 2), -10);
}

#[test]
fn stop_calls_sndstop() {
    let (mut s, _) = setup();
    // _SNDstop (S06) runs on the player's handle; the player is then released.
    assert_eq!(sndpktplay_stop(&mut s, 2), 0);
    assert_eq!(s.ri32(player(&s, 2)), -1);
}
