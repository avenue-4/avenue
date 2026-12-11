//! source/snd/dev/cmn/sstgetrp.c

use crate::cmn::sst::sndstrmi_getstreamptr;
use crate::globals::{sndrequest as rq, sndstream as st};
use crate::mem::{Mem, SndPtr};

/// Returns the request for handle `h`, found in the request list of stream `h & 0xff`.
/// The handle's i32 id identifies the request.
/// Returns null if the handle is negative, the stream does not exist, or no matching request is found.
pub fn sndstrmi_getrequestptr(m: &Mem, h: i32) -> SndPtr {
    if h < 0 {
        return 0;
    }
    let p = sndstrmi_getstreamptr(m, (h.cast_unsigned() & 0xff).cast_signed());
    if p == 0 {
        return 0;
    }
    let mut r = m.r64(p + st::REQUESTS);
    while r != 0 {
        if m.ri32(r + rq::HANDLE) == h {
            return r;
        }
        r = m.r64(r + rq::NEXT);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmn::sst::tests::streams;

    #[test]
    fn finds_the_request_by_handle() {
        let (s, _, q) = streams(3);
        assert_eq!(sndstrmi_getrequestptr(&s, 0x100), q[0]);
        assert_eq!(sndstrmi_getrequestptr(&s, 0x300), q[2]);
        assert_eq!(sndstrmi_getrequestptr(&s, 0x400), 0);
        assert_eq!(sndstrmi_getrequestptr(&s, 0x301), 0); // stream 1: none
        assert_eq!(sndstrmi_getrequestptr(&s, -0x100), 0);
    }
}
