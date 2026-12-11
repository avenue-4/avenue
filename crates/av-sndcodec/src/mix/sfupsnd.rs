//! source/snd/dev/mix/sfupsnd.c: creating a voice's unpack filter.

use super::uip;
use crate::Snd;
use crate::cmn::smemman::sndmemi_allocz;
use crate::dispatch::UNPACK_INIT;
use crate::globals::{SNDGS, SNDMIX, sndmix};
use crate::mem::SndPtr;

/// `sndi_unpackallinit` picks the unpack slot for `codec` (7/8: 3, 4: 9, 10: 6, 15: 15, 16: 18,
/// 64: 21, 9: 0 as 8-bit, anything else: 0 as 16-bit) plus `data ? (arg4 > 0) : 2`.
/// If there is an init function in that slot of `_sndmix`, it allocates the node from the
/// library heap, clearing the u8 field and the u64 field.
/// It fills the unpack-init parameters and runs the init, storing the getframe query it returns
/// in `*getframe`.
/// Returns the node, or 0.
#[allow(clippy::too_many_arguments)]
pub fn sndi_unpackallinit(
    s: &mut Snd,
    source: SndPtr,
    codec: i32,
    mode: i32,
    stereo: i32,
    extra: i32,
    frames: i32,
    voice: i32,
    getframe: SndPtr,
) -> SndPtr {
    let mut is16 = 1;
    let base: u64 = match codec {
        7 | 8 => 3,
        4 => 9,
        64 => 21,
        9 => {
            is16 = 0;
            0
        }
        10 => 6,
        15 => 15,
        16 => 18,
        _ => 0,
    };
    let slot = base + if source != 0 { u64::from(stereo > 0) } else { 2 };
    let init = s.r64(SNDMIX + sndmix::UNPACKINIT + 8 * slot);
    if init == 0 {
        return 0;
    }
    let size = s.ri32(SNDMIX + sndmix::UNPACKSIZE + 4 * slot);
    let node = sndmemi_allocz(s, size);
    s.w8(node + 0x32, 0);
    s.w64(node + 8, 0);
    // The stack local (0x30 bytes) has only these fields written, the getframe slot first.
    // It is mapped for the init call and unmapped afterwards.
    let p = s.alloc(uip::SIZE, "UNPACKINITPARAMS");
    s.w64(p + uip::GETFRAME, 0);
    s.wi32(p + uip::IS16, is16);
    let b = u32::from(s.r8(SNDGS + 0x1b7));
    s.w32(p + uip::SNDGS1B7, b);
    s.wi32(p + uip::VOICE, voice);
    s.w64(p + uip::DATA, source);
    s.wi32(p + uip::ARG5, extra);
    s.wi32(p + uip::FRAMES, frames);
    s.wi32(p + uip::ARG3, mode);
    s.wi32(p + uip::ARG4, stereo);
    UNPACK_INIT.get(init)(s, node, p);
    let r = s.r64(p + uip::GETFRAME);
    s.free(p);
    s.w64(getframe, r);
    node
}

#[cfg(test)]
mod tests;
