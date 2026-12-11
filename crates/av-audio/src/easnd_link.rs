//! The SND library as the AEMS event system links it: [`EaSndLink`] implements
//! [`EaSnd`] over the `av_sndcodec` crate, which carries the SND library and a `DirectSound` shim for macOS.
//! The library is linked statically: `SNDSYS_*`, `SNDSYSI_init`, `SNDfxinitbus` and
//! `SNDmastervol` are direct calls, while `SNDAEMS_*` go through a pointer table
//! (`av_sndcodec::cmn::saems::sndaems_*` read the same slots).
//! Unlike the original game, the library runs over its own flat address space
//! (`av_sndcodec::Mem`), so pointer arguments are copied across here. The following differ in the
//! memory model only; the library sees the same bytes:
//! - `SNDSYSI_init(heap, size, flags)`: the library keeps using the heap after init and the
//!   caller never reads it again, so the library owns a region of `size` bytes seeded from
//!   `heap`. It is released by `SNDSYS_restore`, or at once if the library was already
//!   initialized and did not take it.
//! - `SNDSYS_getopts` / `SNDSYS_setopts`: the 0x100-byte options block (matching the first
//!   0x100 bytes of the global state) is copied through a temporary region.
//! - `SNDAEMS_addsystem(Data())` and `SNDAEMS_addmodulebank(Data(), 0, 0, modulebankmalloc)`:
//!   the system file and the bank are resolved in place in an external region holding their
//!   bytes (via `sndaems_addsystem_bytes` / `sndaems_addmodulebank_bytes`), released when the
//!   library removes them. The region owns its copy, so it lives exactly as long as the library
//!   uses it. The caller keeps the bank alive with `AddRef` until `RemoveBank` /
//!   `RemoveAllBanks` release it in the library, and never touches the bytes in between.
//! - `SNDAEMS_beginevent(&type)` / `SNDAEMS_endevent(h, &type)`: the caller passes the address
//!   of a stack int. The EVENT block the library reads is that int followed by its parameters.
//!   The game's AEMS events take no parameters, so the library never reads past the type; this
//!   code passes the type followed by zeros.

use std::cell::Cell;
use std::rc::Rc;

use av_sndcodec::cmn::saems::{
    sndaems_addmodulebank_bytes, sndaems_addsystem_bytes, sndaems_beginevent, sndaems_endevent,
    sndaems_removemodulebank, sndaems_removesystem, sndaems_setglobal,
};
use av_sndcodec::cmn::seffect::snd_fxinitbus;
use av_sndcodec::cmn::smasterv::snd_mastervol;
use av_sndcodec::cmn::sserver::{sndsys_entercritical, sndsys_leavecritical};
use av_sndcodec::cmn::ssysinit::{sndsys_getopts, sndsys_inited, sndsys_restore, sndsys_setopts, sndsysi_init};
use av_sndcodec::state::SndCell;
use av_sndcodec::{Snd, SndPtr};

use crate::audio_aems_event_system::{EaSnd, set_easnd};
use crate::audio_aems_sound_bank::AudioAEMSSoundBank;
use framework::cast::*;

/// Size of the SNDSYS options block (the bytes of the event system from `opts` onward).
pub const OPTS_SIZE: usize = 0x100;
/// The allocator passed to `SNDAEMS_addmodulebank` when a bank is added.
pub const MODULEBANKMALLOC: u64 = av_sndcodec::mem::IMAGE_BASE + 0x7b_5626;
/// Parameters after the event type in the EVENT block handed to beginevent/endevent (the
/// library reads `nparams` of them; the game's events have none).
const EVENT_PARAMS: usize = 16;

/// Returns its first argument unchanged; the bank is resolved in its own storage.
pub fn modulebankmalloc(_s: &mut Snd, bank: SndPtr, _need: i32, _size: i32) -> SndPtr {
    bank
}

/// The library as the game links it, over one `av_sndcodec` instance (the process-wide `av_sndcodec::state::SND`
/// in the game).
pub struct EaSndLink {
    snd: &'static SndCell,
    /// The region the library took as its heap in `SNDSYSI_init` (0 when none).
    heap: Cell<SndPtr>,
}

impl EaSndLink {
    /// A link over `snd`; registers `modulebankmalloc` with the library's dispatch.
    pub fn new(snd: &'static SndCell) -> Self {
        av_sndcodec::dispatch::AEMS_BANKMALLOC.register(MODULEBANKMALLOC, modulebankmalloc);
        EaSndLink { snd, heap: Cell::new(0) }
    }

    /// The heap region the library holds (0 when none).
    pub fn heap_region(&self) -> SndPtr {
        self.heap.get()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Snd) -> R) -> R {
        self.snd.with(f)
    }

    fn event_block(s: &mut Snd, event: i32) -> SndPtr {
        let p = s.alloc(4 + 4 * EVENT_PARAMS, "AEMS EVENT block");
        s.wi32(p, event);
        p
    }
}

impl EaSnd for EaSndLink {
    /// Takes the library mutex for the calling thread.
    fn entercritical(&self) {
        self.with(sndsys_entercritical);
    }

    /// Releases the library mutex for the calling thread.
    fn leavecritical(&self) {
        self.with(sndsys_leavecritical);
    }

    /// Copies the first 0x100 bytes of the library's global state into `opts`.
    fn getopts(&self, opts: &mut [u8]) -> i32 {
        self.with(|s| {
            let p = s.alloc(OPTS_SIZE, "SNDSYS options block");
            let r = sndsys_getopts(s, p);
            let n = opts.len().min(OPTS_SIZE);
            opts[..n].copy_from_slice(s.bytes(p, n));
            s.free(p);
            r
        })
    }

    /// Writes `opts` back as the library's global state, the first 0x100 bytes.
    fn setopts(&self, opts: &[u8]) -> i32 {
        self.with(|s| {
            let mut b = opts[..opts.len().min(OPTS_SIZE)].to_vec();
            b.resize(OPTS_SIZE, 0);
            let p = s.alloc_bytes(b, "SNDSYS options block");
            let r = sndsys_setopts(s, p);
            s.free(p);
            r
        })
    }

    /// Initializes the library over `heap`. `flags` is passed to the library as a zero-extended 32-bit value.
    fn sysi_init(&self, heap: &mut [u8], size: i32, flags: i32) -> i32 {
        self.with(|s| {
            let mut b = heap[..heap.len().min(size.max(0).wrap::<usize>())].to_vec();
            b.resize(size.max(0).wrap::<usize>(), 0);
            let p = s.alloc_bytes(b, "SNDSYSI heap");
            let was_inited = sndsys_inited(s) != 0;
            let r = sndsysi_init(s, p, size, u64::from(flags.cast_unsigned()));
            if was_inited {
                // Already initialized: the library returned without taking the heap.
                s.free(p);
            } else {
                let old = self.heap.replace(p);
                if old != 0 {
                    s.free(old);
                }
            }
            r
        })
    }

    /// Initializes an effects bus. The call passes zero for two of its five arguments, and the pointer-sized argument is zero-extended.
    fn fxinitbus(&self, bus: i32, a: i32, b: i32, c: i32, d: i32) -> i32 {
        self.with(|s| snd_fxinitbus(s, bus.cast_unsigned(), a, b, u64::from(c.cast_unsigned()), d))
    }

    /// Sets the master volume to `vol`.
    fn mastervol(&self, vol: i32) -> i32 {
        self.with(|s| snd_mastervol(s, vol))
    }

    /// Restores the library state; the heap region is released with it.
    fn restore(&self) -> i32 {
        self.with(|s| {
            let r = sndsys_restore(s);
            if sndsys_inited(s) == 0 {
                let h = self.heap.replace(0);
                if h != 0 {
                    s.free(h);
                }
            }
            r
        })
    }

    /// Adds the system file, given as bytes, to the sound system.
    fn aems_addsystem(&self, system_bytes: &[u8]) -> i32 {
        self.with(|s| sndaems_addsystem_bytes(s, system_bytes.to_vec()))
    }

    /// Removes the system file previously added.
    fn aems_removesystem(&self) {
        self.with(|s| {
            sndaems_removesystem(s);
        });
    }

    /// Begins an AEMS event described by `event`, returning its handle.
    fn aems_beginevent(&self, event: &mut i32) -> i32 {
        self.with(|s| {
            let p = Self::event_block(s, *event);
            let r = sndaems_beginevent(s, p);
            *event = s.ri32(p);
            s.free(p);
            r
        })
    }

    /// Ends the event identified by `handle`; the result is ignored.
    fn aems_endevent(&self, handle: i32, event: &mut i32) {
        self.with(|s| {
            let p = Self::event_block(s, *event);
            sndaems_endevent(s, handle, p);
            *event = s.ri32(p);
            s.free(p);
        });
    }

    /// Sets the AEMS global at `index` to `value`.
    fn aems_setglobal(&self, index: i32, value: i32) -> i32 {
        self.with(|s| sndaems_setglobal(s, index, value))
    }

    /// Adds the module bank. `a` is the name pointer and `b` the user value; both are passed as 0, so the name is null.
    fn aems_addmodulebank(&self, bank: &AudioAEMSSoundBank, a: i32, b: i32) -> i32 {
        debug_assert_eq!(a, 0, "SNDAEMS_addmodulebank: SC4 passes a null name");
        let bytes = bank.data().clone();
        self.with(|s| sndaems_addmodulebank_bytes(s, bytes, None, b, MODULEBANKMALLOC))
    }

    /// Removes the module bank identified by `handle`; the result is ignored.
    fn aems_removemodulebank(&self, handle: i32) {
        self.with(|s| {
            sndaems_removemodulebank(s, handle);
        });
    }
}

/// Links the library the way the original does (statically, so always there): the process-wide
/// instance plays its `AudioQueues` on the port's cpal mixer (`attach_process_output`;
/// `AVENUE_MUTE=1` never starts the stream, so nothing is heard) and [`EaSndLink`] over it is
/// installed for AudioAEMSEventSystem. Called at boot before any service Init.
pub fn install() {
    av_sndcodec::state::SND.with(av_sndcodec::mac::audio_queue::attach_process_output);
    set_easnd(Some(Rc::new(EaSndLink::new(&av_sndcodec::state::SND))));
}

#[cfg(test)]
mod tests;
