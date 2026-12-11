use super::*;
use crate::globals::sndrequest as rq;
use framework::cast::*;

/// Two streams (`_sndss[0]`, `[1]` null, count 3) over a heap; stream 0 has `n` requests
/// (handles `k << 8`, the first pushed last = the head).
pub(crate) fn streams(n: u64) -> (Snd, SndPtr, Vec<SndPtr>) {
    let mut s = Snd::new();
    crate::test_util::heap(&mut s);
    s.w8(SNDGS + sndgs::INITED, 1);
    s.w8(SNDGS + sndgs::NPKTPLAYERS, 3);
    let p = s.alloc(0x200, "stream");
    s.w64(SNDSS, p);
    let mut q = Vec::new();
    for k in (0..n).rev() {
        let r = s.alloc(0x40, "request");
        s.wi32(r + rq::HANDLE, ((k + 1) << 8).trunc::<i32>());
        sndlinki_push(&mut s, p + st::REQUESTS, r);
        q.insert(0, r);
    }
    (s, p, q)
}

#[test]
fn getstreamptr_bounds() {
    let (s, p, _) = streams(0);
    assert_eq!(sndstrmi_getstreamptr(&s, 0), p);
    assert_eq!(sndstrmi_getstreamptr(&s, 1), 0);
    assert_eq!(sndstrmi_getstreamptr(&s, 3), 0);
    assert_eq!(sndstrmi_getstreamptr(&s, -1), 0); // unsigned compare
}

#[test]
fn purge_frees_buffers_and_recycles_requests() {
    let (mut s, p, q) = streams(2);
    s.memset(p + 0x30, 0xee, 0xf0);
    s.memset(p + 0x24, 0xee, 8); // (the u16 rates; NBUFS at +0x2a is set below)
    s.wi32(p + st::PLAYER, -1);
    s.w8(p + st::NOKILL, 1);
    s.w8(p + st::NBUFS, 2);
    let (b0, b1) = (sndmemi_allocz_t(&mut s), sndmemi_allocz_t(&mut s));
    s.w64(p + st::BUFS, b0);
    s.w64(p + st::BUFS + 8, b1);
    s.w8(p + st::F10, 7);
    s.w64(p + st::F190, 9);
    assert_eq!(snd_strm_purge(&mut s, 0), 0);
    // Both buffers were freed: first fit hands them out again.
    assert_eq!((sndmemi_allocz_t(&mut s), sndmemi_allocz_t(&mut s)), (b0, b1));
    assert_eq!((s.r64(p + st::REQUESTS), s.r32(p + st::REQUESTS + 0x10)), (0, 0));
    assert_eq!((s.r64(p + st::FREE), s.r32(p + st::FREE + 0x10)), (q[1], 2)); // popped in order, pushed at the head
    assert_eq!((s.ri32(p + st::PLAYER), s.r8(p + st::F10), s.r64(p + 0x24), s.r64(p + st::F190)), (-1, 0, 0, 0));
    assert!(s.bytes(p + 0x30, 0xf0).iter().all(|&b| b == 0));
    assert_eq!(snd_strm_purge(&mut s, 1), -8);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(snd_strm_purge(&mut s, 0), -10);
}

fn sndmemi_allocz_t(s: &mut Snd) -> SndPtr {
    crate::cmn::smemman::sndmemi_allocz(s, 64)
}
