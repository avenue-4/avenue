use crate::globals::{SNDGS, SNDMIX, SNDPPS, sndgs, sndmix, voice};
use crate::mix::{sx87d16, uip};
use crate::{Snd, SndPtr};
use framework::cast::*;

fn coda_new(s: &mut Snd, n: u64) -> SndPtr {
    s.alloc(n.wrap::<usize>(), "coda")
}
fn coda_delete(s: &mut Snd, p: SndPtr) {
    assert!(s.free(p), "CODADelete of an unknown block");
}

/// An instance with what the mixer init sets up for the unpackers: `_s8toftable`, the
/// 16-bit decoder pointer and coda allocator hooks (test doubles over `Mem::alloc`).
pub fn snd_mixer() -> Snd {
    let mut s = Snd::new();
    crate::mix::s8toftab::inits8toftable(&mut s);
    s.w64(SNDMIX + sndmix::DECODE16, sx87d16::DECODE16X87);
    crate::dispatch::CODA_NEW.register(0x7200_0001, coda_new);
    crate::dispatch::CODA_DELETE.register(0x7200_0002, coda_delete);
    crate::coda::coda::coda_set_new(&mut s, 0x7200_0001);
    crate::coda::coda::coda_set_delete(&mut s, 0x7200_0002);
    s
}

/// The library heap (`SNDMEMI_init` over a 64 KB block).
pub fn heap(s: &mut Snd) {
    let h = s.alloc(0x1_0000, "heap");
    crate::cmn::smemman::sndmemi_init(s, h, 0x1_0000);
}

/// A node of `size` bytes (filled with 0xcc) and its init params, after running `init`.
pub fn init_node(
    s: &mut Snd,
    size: usize,
    sample_data: SndPtr,
    frames: i32,
    is16: i32,
    init: fn(&mut Snd, SndPtr, SndPtr),
) -> (SndPtr, SndPtr) {
    let node = s.alloc_bytes(vec![0xcc; size], "node");
    let p = s.alloc(uip::SIZE, "params");
    s.w64(p + uip::DATA, sample_data);
    s.wi32(p + uip::FRAMES, frames);
    s.wi32(p + uip::IS16, is16);
    s.wi32(p + uip::VOICE, 0);
    init(s, node, p);
    (node, p)
}

/// Voice 0 (a master, handle 0x100) with packet player 0 queuing `frames` (data, size) on
/// channel 0. The player's driving channel is -1, so `get` and `freeframes` do no callback
/// bookkeeping. Returns the frames' data addresses.
pub fn player(s: &mut Snd, frames: &[(Vec<u8>, i32)]) -> Vec<SndPtr> {
    let vt = s.alloc(0x98, "voices");
    s.w64(SNDGS + sndgs::VOICES, vt);
    s.wi16(SNDGS + sndgs::NVOICES, 1);
    s.wi32(vt + voice::HANDLE, 0x100);
    s.wi16(vt + voice::MASTER, -1);
    s.w8(vt + voice::STATE, 1);
    s.w8(SNDGS + sndgs::NPKTPLAYERS, 1);
    let p = s.alloc(0x74 + 40 * 8, "player");
    s.w64(SNDPPS + 0x608, p);
    s.wi32(p, 0x100);
    s.wi16(p + 0x18, 8);
    s.wi8(p + 0x1a, -1);
    s.wi16(p + 0x10, frames.len().trunc::<i16>());
    let mut v = vec![];
    for (k, (d, n)) in frames.iter().enumerate() {
        let a = s.alloc_bytes(d.clone(), "frame");
        let f = p + 0x74 + 40 * k as u64;
        s.wi32(f, *n);
        s.w64(f + 4, a);
        v.push(a);
    }
    v
}
