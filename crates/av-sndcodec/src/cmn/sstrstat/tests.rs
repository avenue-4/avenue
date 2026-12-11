use super::*;
use crate::cmn::sst::tests::streams;

#[test]
fn status_states_and_times() {
    let (mut s, p, q) = streams(2);
    let out = s.alloc(16, "status");
    s.w16(p + st::PLAYRATE, 1000);
    s.w16(p + st::QUEUERATE, 500);
    for (r, played, total, buf) in [(q[0], 250u32, 1250u32, 100u32), (q[1], 0, 500, 50)] {
        s.w32(r + rq::PLAYED, played);
        s.w32(r + rq::TOTAL, total);
        s.w32(r + rq::BUFFERED, buf);
    }
    assert_eq!(snd_strm_requeststatus(&mut s, 0x100, out), 0);
    assert_eq!(s.ri32(out), 0); // inactive
    s.w8(q[0] + rq::ACTIVE, 1);
    s.w8(q[1] + rq::ACTIVE, 1);
    assert_eq!(snd_strm_requeststatus(&mut s, 0x100, out), 0);
    assert_eq!((s.ri32(out), s.ri32(out + 4), s.ri32(out + 8), s.ri32(out + 12)), (2, 250, 1000, 100));
    assert_eq!(snd_strm_requeststatus(&mut s, 0x200, out), 0);
    assert_eq!((s.ri32(out), s.ri32(out + 4), s.ri32(out + 8), s.ri32(out + 12)), (1, 0, 1000, 100));
    assert_eq!(snd_strm_requeststatus(&mut s, 0x500, out), 0);
    assert_eq!((s.ri32(out), s.r64(out + 4)), (3, 0));
    assert_eq!(snd_strm_requeststatus(&mut s, 0x101, out), -8);
    assert_eq!(snd_strm_requeststatus(&mut s, -1, out), -8);
    s.w8(SNDGS + sndgs::INITED, 0);
    s.w32(out, 9);
    assert_eq!(snd_strm_requeststatus(&mut s, 0x100, out), -10);
    assert_eq!(s.r32(out), 0); // cleared first
}
