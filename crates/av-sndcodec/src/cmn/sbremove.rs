//! source/snd/dev/cmn/sbremove.c

use crate::Snd;
use crate::cmn::sbadd::{sndbanki_userdatacallback, sndipatchheader_c1};
use crate::cmn::sballoc::{bankver5, sndbanki_getppatch};
use crate::cmn::sbvalid::sndbanki_valid;
use crate::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::cmn::sstop::snd_stop;
use crate::cmn::stpparse::{ipatch, sndi_parsetimbre};
use crate::globals::{SNDGS, sndgs, voice};
use crate::mem::IMAGE_BASE;
use crate::win::sdresolv::sndplatform_removetimbre;
use framework::cast::*;

pub const ADDR_BANKREMOVE: u64 = IMAGE_BASE + 0x8e_5e90;

/// Removes a sound bank from the table. Passing -1 removes every slot; each individual removal's result is ignored and the call returns 0.
/// Otherwise the bank must be valid, or -8 is returned. Inside a critical section, it stops every voice whose bank is `b`, walks every timbre of every patch to remove it from the platform, and passes each timbre's user data to the callbacks (event 2). The slot is then cleared. Returns 0, or -10 if called before initialisation.
pub fn snd_bankremove(s: &mut Snd, b: i32) -> i32 {
    let hdr = s.alloc(ipatch::SIZE.wrap::<usize>(), "SNDIPATCHHEADER");
    let cur = s.alloc(8, "patch cursor");
    sndipatchheader_c1(s, hdr);
    let r = bankremove(s, b, hdr, cur);
    s.free(cur);
    s.free(hdr);
    r
}

fn bankremove(s: &mut Snd, b: i32, hdr: u64, cur: u64) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    if b == -1 {
        if s.r16(SNDGS + sndgs::NBANKS) == 0 {
            return 0;
        }
        let mut i = 0i32;
        loop {
            snd_bankremove(s, i);
            i += 1;
            if i >= i32::from(s.r16(SNDGS + sndgs::NBANKS)) {
                break;
            }
        }
        return 0;
    }
    if sndbanki_valid(s, b) != 0 {
        return -8;
    }
    sndsys_entercritical(s);
    let off = (i64::from(b) << 4).cast_unsigned();
    let bank = s.r64(s.r64(SNDGS + sndgs::BANKS) + off);
    let mut n = s.ri16(SNDGS + sndgs::NVOICES);
    if n > 0 {
        let mut i = 0i64;
        loop {
            let vp = s.r64(SNDGS + sndgs::VOICES) + i.cast_unsigned() * voice::SIZE;
            if i32::from(s.ri16(vp + 0xe)) == b {
                let h = s.ri32(vp);
                snd_stop(s, h);
                n = s.ri16(SNDGS + sndgs::NVOICES);
            }
            i += 1;
            if i >= i64::from(n) {
                break;
            }
        }
    }
    if s.r16(bank + bankver5::NPATCHES) != 0 {
        let mut i = 0i32;
        loop {
            let p = sndbanki_getppatch(s, bank, i);
            s.w64(cur, p);
            if p != 0 {
                s.w64(cur, p + 4);
                loop {
                    let more = sndi_parsetimbre(s, cur, hdr);
                    sndplatform_removetimbre(s, hdr);
                    sndbanki_userdatacallback(s, hdr, 2);
                    if more == 0 {
                        break;
                    }
                }
            }
            i += 1;
            if i >= i32::from(s.r16(bank + bankver5::NPATCHES)) {
                break;
            }
        }
    }
    let e = s.r64(SNDGS + sndgs::BANKS) + off;
    s.w64(e, 0);
    s.w8(e + 8, 0);
    sndsys_leavecritical(s);
    0
}

#[cfg(test)]
pub(crate) mod tests;
