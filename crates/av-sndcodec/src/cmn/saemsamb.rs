//! source/snd/dev/cmn/saemsamb.c: adding an AEMS module bank (`SNDAEMSI_addmodulebank`, the
//! initial value of `_SNDAEMS_addmodulebank`) and its header swapper.

use crate::Snd;
use crate::cmn::saems::{mbank, sndaemsi_resolvemodulebank, swap_int, swap_short, swap_ushort};
use crate::cmn::sbadd::snd_bankadd;
use crate::cmn::sbhdrcpy::snd_bankheadercopy;
use crate::cmn::sbhdrsze::snd_bankheadersize;
use crate::cmn::smemman::{sndmemi_allocz, sndmemi_free};
use crate::dispatch::AEMS_BANKMALLOC;
use crate::globals::{SNDAEMS, SNDGS, sndaems as ga, sndgs};
use crate::mac::enum_list_swap::{reset_swap_complinks, reset_swap_connectionlists, reset_swap_enumlists};
use crate::mem::{IMAGE_BASE, Mem, SndPtr};
use framework::cast::*;

pub const ADDR_ADDMODULEBANK: u64 = IMAGE_BASE + 0x8e_7cba;

/// Swaps the header fields of a module bank load record, passing each through the no-op swappers.
pub fn swap_modulebank(m: &mut Mem, p: SndPtr) {
    swap_short(m, p);
    for o in [4, 8, 0xc, 0x10] {
        swap_int(m, p + o);
    }
    swap_ushort(m, p + 0x14);
    for o in [0x16, 0x18, 0x1a] {
        swap_short(m, p + o);
    }
    for o in [0x1c, 0x20, 0x24, 0x28, 0x2c, 0x30, 0x34] {
        swap_int(m, p + o);
    }
}

/// Adds a module bank to the sound system and returns its slot. Returns -10 if called before initialisation.
/// Resets the swap guards and swaps the header, then allocates the MODULEBANK. Header fields are copied in, and its data holds the offset and size of the two embedded SND banks.
/// Takes the first free of the 16 bank slots. Known quirk: when all 16 are in use it takes slot 16, which is past the end of the table.
/// Adds the embedded SND banks. If that fails, frees the MODULEBANK and returns the error.
/// Asks the caller's allocator for the final buffer, sized to the data, or to the module part plus the header of a bank that answered 7.
/// If the allocator returns a different buffer, copies the module part there followed by the bank headers. Known quirk: the second header goes after the header size of the second bank, not the first.
/// Resolves the module bank within that buffer, records the two bank handles, and returns the slot.
pub fn sndaemsi_addmodulebank(s: &mut Snd, bank: SndPtr, name: SndPtr, user: i32, malloc: u64) -> i32 {
    // The two `_SNDbankadd` handles live in the original's frame (-0x30, -0x2c(%rbp)).
    let hs = s.alloc(8, "addmodulebank handles");
    s.wi32(hs, -1);
    s.wi32(hs + 4, -1);
    let r = add(s, bank, name, user, malloc, hs);
    s.free(hs);
    r
}

fn add(s: &mut Snd, src: SndPtr, name: SndPtr, user: i32, malloc: u64, hs: SndPtr) -> i32 {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return -10;
    }
    reset_swap_enumlists(s);
    reset_swap_complinks(s);
    reset_swap_connectionlists(s);
    swap_modulebank(s, src);
    let mb = sndmemi_allocz(s, mbank::SIZE.trunc::<i32>());
    let v = s.r16(src);
    s.w16(mb, v);
    for o in [2u64, 3] {
        let v = s.r8(src + o);
        s.w8(mb + o, v);
    }
    let size = s.ri32(src + 4);
    s.wi32(mb + mbank::DATASIZE, size);
    for o in [8u64, 0xc] {
        let v = s.r32(src + o);
        s.w32(mb + o, v);
    }
    for (d, o) in [(0x18u64, 0x14u64), (0x1a, 0x16), (0x1c, 0x18), (0x1e, 0x1a)] {
        let v = s.r16(src + o);
        s.w16(mb + d, v);
    }
    let info = s.bytes(src + 0x1c, 16).to_vec();
    s.write_bytes(mb + mbank::BANKINFO, &info);
    let word = |k: usize| i32::from_le_bytes(info[4 * k..4 * k + 4].try_into().unwrap());
    // The module part: the data without the two SND banks.
    let r15 = size.wrapping_sub(word(1)).wrapping_sub(word(3));
    let banks = s.r64(SNDAEMS + ga::BANKS);
    let mut slot = 0u64;
    loop {
        if s.r64(banks + 8 * slot) == 0 {
            break;
        }
        let more = slot < 15;
        slot += 1;
        if !more {
            break;
        }
    }
    let at = |p: SndPtr, o: i32| p.wrapping_add(i64::from(o).cast_unsigned());
    let mut eax = 0;
    let (r14, ecx) = if word(0) != 0 {
        let r = snd_bankadd(s, hs, at(src, word(0)));
        if r < 0 {
            sndmemi_free(s, mb);
            return r;
        }
        (r, s.ri32(src + 0x24))
    } else {
        (0, word(2))
    };
    let mut need = None;
    if ecx != 0 {
        eax = snd_bankadd(s, hs + 4, at(src, ecx));
        if eax < 0 {
            sndmemi_free(s, mb);
            return eax;
        }
        if r14 != 0 && eax != 0 {
            need = Some(size);
        }
    }
    let need = need.unwrap_or_else(|| {
        if r14 == 7 {
            snd_bankheadersize(s, s.ri32(hs)).wrapping_add(r15)
        } else if eax == 7 {
            snd_bankheadersize(s, s.ri32(hs + 4)).wrapping_add(r15)
        } else {
            size
        }
    });
    let nb = AEMS_BANKMALLOC.get(malloc)(s, src, need, size);
    let mut data = src;
    if nb != src {
        s.memcpy(nb, src, i64::from(r15).wrap::<usize>());
        let mut d = at(nb, r15);
        if s.ri32(nb + 0x1c) != 0 {
            let h = s.ri32(hs);
            snd_bankheadercopy(s, d, h);
        }
        if s.ri32(nb + 0x24) != 0 {
            let h = s.ri32(hs + 4);
            d = d.wrapping_add(i64::from(snd_bankheadersize(s, h)).cast_unsigned());
            snd_bankheadercopy(s, d, h);
        }
        data = nb;
    }
    sndaemsi_resolvemodulebank(s, mb, data, name, user);
    let info = s.r64(mb + mbank::INFO);
    let (h1, h2) = (s.ri32(hs), s.ri32(hs + 4));
    s.wi32(info, h1);
    s.wi32(info + 4, h2);
    let banks = s.r64(SNDAEMS + ga::BANKS);
    s.w64(banks + 8 * slot, mb);
    slot.trunc::<i32>()
}
