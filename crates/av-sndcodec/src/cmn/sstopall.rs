use crate::Snd;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::cmn::sstop::snd_stop;
use crate::globals::{SNDGS, sndgs, voice};

/// Stops every voice, one handle at a time, inside a critical section.
pub fn snd_stopall(s: &mut Snd) {
    sndsys_entercritical(s);
    let mut i = 0i64;
    while i < i64::from(s.ri16(SNDGS + sndgs::NVOICES)) {
        let t = s.r64(SNDGS + sndgs::VOICES);
        let h = s.ri32(t + i.cast_unsigned() * voice::SIZE);
        snd_stop(s, h);
        i += 1;
    }
    sndsys_leavecritical(s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::globals::{SNDDRV, drvvoice as dv, snddrv};

    #[test]
    fn stops_all_voices_and_balances_the_depth() {
        let mut s = crate::cmn::sstop::tests::voices();
        s.w8(SNDGS + sndgs::INITED, 1);
        snd_stopall(&mut s);
        let t = s.r64(SNDDRV + snddrv::VOICES);
        let n: Vec<u32> = (0..3).map(|i| s.r32(t + i * dv::SIZE + dv::NODE + 4)).collect();
        // voice 0 stops 0 and 2, voice 1 itself, voice 2 again 0 and 2
        assert_eq!(n, vec![2, 1, 2]);
        assert_eq!(s.r8(SNDGS + sndgs::CRITDEPTH), 0);
    }
}
