//! Software filter graph (SFILTER nodes) and its DSP filters, the interleaver, the scalar mixer and the time stretcher, plus the sample decoders (8/16-bit PCM, MUT, XA) and the unpack filters that head each voice's filter chain.
//! Every filter node starts with the same header:
//! a run function pointer ([`crate::dispatch::FILTER`]), a restore function pointer
//! ([`crate::dispatch::FILTER_RESTORE`]), the upstream nodes for input 1 and input 2,
//! the downstream nodes for output 1 and output 2, a u16 order key used when nodes are
//! added to the graph, a u8 holding the input port this node is fed on (passed to the
//! upstream run call), and a u8 that is cleared on every creation. The filter's own state
//! follows the header.
//! A run function is `unsigned run(node, frames, a, b, port)`: it asks its upstream node for
//! `frames` samples with the two buffers swapped (`run(up, frames, b, a, node->port)`, so the
//! upstream writes its output into `a`) and then filters `a` into `b`. Buffers are `float`
//! arrays in [`Mem`]. The final stage writes 16-bit PCM.

use std::sync::Once;

use crate::Snd;
use crate::dispatch::{DECODE, FILTER, FILTER_RESTORE, FX_ADD, FX_INIT, GETFRAME, UNPACK_INIT};
use crate::mem::{Mem, SndPtr};
use framework::cast::*;

pub mod s8toftab;
pub mod scrsfc;
pub mod scrsfl;
pub mod sdecmut;
pub mod sfamplf;
pub mod sfbpffir8;
pub mod sfecho;
pub mod sfft16;
pub mod sfhpffir8;
pub mod sfilter;
pub mod sfir;
pub mod sfir8;
pub mod sflpf;
pub mod sflpffir8;
pub mod sfmixer;
pub mod sfreson;
pub mod sfrsf;
pub mod sfsplit;
pub mod sfsrc;
pub mod sfupsnd;
pub mod sfxrev;
pub mod sfxrevc;
pub mod sinit16;
pub mod sinit8;
pub mod sinitut;
pub mod sinitxa;
pub mod sinterl;
pub mod smixc;
pub mod smixer;
pub mod smixfram;
pub mod smixfx;
pub mod smixhip;
pub mod smixlowp;
pub mod smixptch;
pub mod smixtmul;
pub mod stretch;
pub mod supf;
pub mod suplf;
pub mod supmutf;
pub mod supmutpf;
pub mod suppf;
pub mod supxaf;
pub mod supxalf;
pub mod supxapf;
pub mod sx87d16;
pub mod sx87d8;

/// Node header offsets (see the module doc).
pub mod node {
    pub const RUN: u64 = 0x00;
    pub const RESTORE: u64 = 0x08;
    pub const IN1: u64 = 0x10;
    pub const IN2: u64 = 0x18;
    pub const OUT1: u64 = 0x20;
    pub const OUT2: u64 = 0x28;
    pub const ORDER: u64 = 0x30;
    pub const PORT: u64 = 0x32;
    pub const F33: u64 = 0x33;
}

/// `callq *(%rdi)` on a node: runs the filter whose run pointer is at `node`+0.
pub fn call_filter(s: &mut Snd, node: SndPtr, n: u32, a: SndPtr, b: SndPtr, port: i32) -> u32 {
    let f = FILTER.get(s.r64(node + node::RUN));
    f(s, node, n, a, b, port)
}

/// Pulls `n` frames from the upstream node stored in `IN1` into `a` (the original's
/// `if (node->in1) { if (!in1->run(in1, n, b, a, node->port)) return 0; }`), returning the
/// upstream's result, or `n` when there is no upstream.
pub(crate) fn pull(s: &mut Snd, node: SndPtr, n: u32, a: SndPtr, b: SndPtr) -> Option<u32> {
    let up = s.r64(node + node::IN1);
    if up == 0 {
        return Some(n);
    }
    let port = i32::from(s.r8(node + node::PORT));
    match call_filter(s, up, n, b, a, port) {
        0 => None,
        r => Some(r),
    }
}

/// The create functions' header reset: `F33` is set to 0 and the five qword fields from the
/// restore pointer through the downstream nodes are cleared.
pub(crate) fn clear_header(m: &mut Mem, node: SndPtr) {
    m.w8(node + node::F33, 0);
    for off in [0x28, 0x20, 0x18, 0x10, 0x08] {
        m.w64(node + off, 0);
    }
}

/// A C `int` byte count passed to memcpy/memset as `size_t` (`movslq`): a negative count becomes
/// a huge size, which faults in the original and panics here.
#[inline]
pub(crate) fn csize(n: i32) -> usize {
    i64::from(n).wrap::<usize>()
}

/// The 32-bit float at `p + 4*i`.
#[inline]
pub(crate) fn f32_at(m: &Mem, p: SndPtr, i: u64) -> f32 {
    m.rf32(p.wrapping_add(i.wrapping_mul(4)))
}

/// Layout of the 0x30-byte `UNPACKINITPARAMS` struct, which is a stack local in the unpack-all initialiser.
pub mod uip {
    /// void*: the sample data (null for a packet-streamed voice).
    pub const DATA: u64 = 0x00;
    /// i32: argument 5 of `SNDI_unpackallinit`.
    pub const ARG5: u64 = 0x0c;
    /// i32: the length in frames (argument 6).
    pub const FRAMES: u64 = 0x10;
    /// i32: argument 3.
    pub const ARG3: u64 = 0x14;
    /// i32: argument 4 (> 0 picks the slot after the one-shot one).
    pub const ARG4: u64 = 0x18;
    /// i32: 1 for 16-bit pcm, 0 for 8-bit (codec 9).
    pub const IS16: u64 = 0x1c;
    /// i32: the voice (argument 7).
    pub const VOICE: u64 = 0x20;
    pub const SNDGS1B7: u64 = 0x24;
    /// int (*)(void*): the "frames played" query the init returns.
    pub const GETFRAME: u64 = 0x28;
    pub const SIZE: usize = 0x30;
}

/// A C stack local of `size` bytes for a callee that takes its address: a zeroed block mapped
/// for the call and unmapped after (the original's stack bytes are garbage; none of the locals
/// is read before it is written).
pub(crate) fn with_local<R>(m: &mut Mem, size: usize, f: impl FnOnce(&mut Mem, SndPtr) -> R) -> R {
    let p = m.alloc(size, "stack local");
    let r = f(m, p);
    m.free(p);
    r
}

/// [`with_local`] for a callee that needs the whole instance.
pub(crate) fn with_local_snd<R>(s: &mut Snd, size: usize, f: impl FnOnce(&mut Snd, SndPtr) -> R) -> R {
    let p = s.alloc(size, "stack local");
    let r = f(s, p);
    s.free(p);
    r
}

/// Registers every run/restore function of this directory in the dispatch tables (once).
pub fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        FILTER.register(sfamplf::ADDR_AMPLF, sfamplf::sfilter_amplf);
        FILTER.register(sfrsf::ADDR_RSF, sfrsf::sfilter_rsf);
        crate::dispatch::RSF_CORE.register(sfrsf::ADDR_RSFLC, scrsfl::rsflc);
        crate::dispatch::RSF_CORE.register(sfrsf::ADDR_RSFCC, scrsfc::rsfcc);
        crate::dispatch::RSF_CORE.register(sfrsf::ADDR_RSFCSSE, sfrsf::rsfc_empty);
        crate::dispatch::RSF_CORE.register(sfrsf::ADDR_RSFC3DN, sfrsf::rsfc_empty);
        FILTER.register(sfbpffir8::ADDR_BPFFIR8, sfbpffir8::sfilter_bpffir8);
        FILTER.register(sfecho::ADDR_ECHO, sfecho::sfilter_echo);
        FILTER.register(sfft16::ADDR_FT16, sfft16::sfilter_ft16);
        FILTER.register(sfhpffir8::ADDR_HPFFIR8, sfhpffir8::sfilter_hpffir8);
        FILTER.register(sflpf::ADDR_LPFRC, sflpf::sfilter_lpfrc);
        FILTER.register(sflpffir8::ADDR_LPFFIR8, sflpffir8::sfilter_lpffir8);
        FILTER.register(sfmixer::ADDR_MIXER, sfmixer::sfilter_mixer);
        FILTER.register(sfreson::ADDR_RESON, sfreson::sfilter_reson);
        FILTER.register(sfsplit::ADDR_SPLITTER, sfsplit::sfilter_splitter);
        FILTER.register(sfsrc::ADDR_SRC, sfsrc::sfilter_src);
        FILTER.register(stretch::ADDR_TIMESTRETCH, stretch::sfilter_timestretch);
        FILTER_RESTORE.register(sfecho::ADDR_ECHORESTORE, |s, p| sfecho::sfilter_echorestore(s, p));
        FILTER_RESTORE.register(sfmixer::ADDR_MIXERRESTORE, |s, p| sfmixer::sfilter_mixerrestore(s, p));
        FILTER_RESTORE.register(sfsplit::ADDR_SPLITRESTORE, |s, p| sfsplit::sfilter_splitrestore(s, p));
        UNPACK_INIT.register(supf::UNPACKFINIT, supf::sfilter_unpackfinit);
        UNPACK_INIT.register(suppf::UNPACKPFINIT, suppf::sfilter_unpackpfinit);
        UNPACK_INIT.register(supmutf::UNPACKMTFINIT, supmutf::sfilter_unpackmtfinit);
        UNPACK_INIT.register(supmutpf::UNPACKMTPFINIT, supmutpf::sfilter_unpackmtpfinit);
        UNPACK_INIT.register(supxaf::UNPACKXAFINIT, supxaf::sfilter_unpackxafinit);
        UNPACK_INIT.register(supxalf::UNPACKXALFINIT, supxalf::sfilter_unpackxalfinit);
        UNPACK_INIT.register(suplf::UNPACKLFINIT, suplf::sfilter_unpacklfinit);
        UNPACK_INIT.register(supxapf::UNPACKXAPFINIT, supxapf::sfilter_unpackxapfinit);
        // Unpack filters return an `int` (`-1` once finished). Downstream filters call the run pointer as `unsigned`, so the value is reinterpreted bit for bit (`as u32`).
        FILTER.register(supf::UNPACKF, |s, node, n, a, b, port| {
            supf::sfilter_unpackf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(suppf::UNPACKPF, |s, node, n, a, b, port| {
            suppf::sfilter_unpackpf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(supmutf::UNPACKMTF, |s, node, n, a, b, port| {
            supmutf::sfilter_unpackmtf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(supmutpf::UNPACKMTPF, |s, node, n, a, b, port| {
            supmutpf::sfilter_unpackmtpf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(supxaf::UNPACKXAF, |s, node, n, a, b, port| {
            supxaf::sfilter_unpackxaf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(supxalf::UNPACKXALF, |s, node, n, a, b, port| {
            supxalf::sfilter_unpackxalf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(suplf::UNPACKLF, |s, node, n, a, b, port| {
            suplf::sfilter_unpacklf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER.register(supxapf::UNPACKXAPF, |s, node, n, a, b, port| {
            supxapf::sfilter_unpackxapf(s, node, n, a, b, port).cast_unsigned()
        });
        FILTER_RESTORE.register(supxaf::UNPACKXAFRESTORE, supxaf::sfilter_unpackxafrestore);
        FILTER_RESTORE.register(supxalf::UNPACKXALFRESTORE, supxalf::sfilter_unpackxalfrestore);
        FILTER_RESTORE.register(supxapf::UNPACKXAPFRESTORE, supxapf::sfilter_unpackxapfrestore);
        GETFRAME.register(supf::UNPACKFGETFRAME, supf::sfilter_unpackfgetframe);
        GETFRAME.register(supmutf::UNPACKGETFRAMEMTF, supmutf::sfilter_unpackgetframemtf);
        GETFRAME.register(supxaf::UNPACKGETFRAMEXAF, supxaf::sfilter_unpackgetframexaf);
        GETFRAME.register(supxalf::UNPACKGETFRAMEXALF, supxalf::sfilter_unpackgetframexalf);
        GETFRAME.register(suplf::UNPACKLFGETFRAME, suplf::sfilter_unpacklfgetframe);
        DECODE.register(sx87d16::DECODE16X87, sx87d16::decode16x87);
        DECODE.register(sx87d8::DECODE8X87, sx87d8::decode8x87);
        smixer::register();
        FX_INIT.register(smixfx::ADDR_FXINIT, smixfx::sndmixi_fxinit);
        FX_ADD.register(smixfx::ADDR_FXADD, smixfx::sndmixi_fxadd);
        FX_ADD.register(smixfx::ADDR_MODLAPIFXADD, smixfx::sndmixi_modlapifxadd);
    });
}

#[cfg(test)]
pub(crate) mod testutil {
    //! Small doubles for the unit tests: a heap, buffers and a recording upstream node.
    use super::*;
    use crate::cmn::smemman::sndmemi_init;

    /// A fresh instance with a 200000-byte SNDMEMI heap (the size the game hands to `SNDSYSI_init`).
    pub fn snd_with_heap() -> (Snd, SndPtr) {
        let mut s = Snd::new();
        let heap = s.alloc(200_064, "heap");
        sndmemi_init(&mut s, heap, 200_000);
        (s, heap)
    }

    pub fn floats(s: &mut Snd, v: &[f32], name: &str) -> SndPtr {
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        s.alloc_bytes(b, name)
    }

    pub fn read_floats(m: &Mem, p: SndPtr, n: usize) -> Vec<f32> {
        (0..n as u64).map(|i| f32_at(m, p, i)).collect()
    }

    /// A source node (the original `SFILTER_src`) over `data`, connected as `node`'s input 1.
    pub fn source_into(s: &mut Snd, node: SndPtr, samples: &[f32]) -> SndPtr {
        let d = floats(s, samples, "src data");
        let src = s.alloc(0x40, "src node");
        sfsrc::sfilter_createsource(s, src);
        sfsrc::sfilter_initsource(s, src, d);
        assert_eq!(sfilter::sfilter_connect(s, src, node, 1, 1), 0);
        src
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod unpack_tests {
    use crate::dispatch::*;
    use crate::mem::IMAGE_BASE;

    #[test]
    fn a_new_instance_has_every_stored_pointer_registered() {
        let _ = crate::Snd::new();
        for a in [
            IMAGE_BASE + 0x8f_42b4,
            IMAGE_BASE + 0x8e_f5fd,
            IMAGE_BASE + 0x8e_f464,
            IMAGE_BASE + 0x8e_f7d8,
            IMAGE_BASE + 0x8f_272b,
            IMAGE_BASE + 0x8e_f9ab,
        ] {
            assert!(UNPACK_INIT.find(a).is_some(), "{a:#x}");
        }
        for a in [
            IMAGE_BASE + 0x8f_41ee,
            IMAGE_BASE + 0x8e_f4f6,
            IMAGE_BASE + 0x8e_f352,
            IMAGE_BASE + 0x8e_f657,
            IMAGE_BASE + 0x8f_2670,
            IMAGE_BASE + 0x8e_f830,
        ] {
            assert!(FILTER.find(a).is_some(), "{a:#x}");
        }
        for a in [IMAGE_BASE + 0x8f_26e1, IMAGE_BASE + 0x8e_f961] {
            assert!(FILTER_RESTORE.find(a).is_some(), "{a:#x}");
        }
        for a in [IMAGE_BASE + 0x8f_41e5, IMAGE_BASE + 0x8e_f349, IMAGE_BASE + 0x8f_26d8] {
            assert!(GETFRAME.find(a).is_some(), "{a:#x}");
        }
        for a in [IMAGE_BASE + 0x8f_2619, IMAGE_BASE + 0x8f_355d] {
            assert!(DECODE.find(a).is_some(), "{a:#x}");
        }
        assert!(XA_PACKET.find(IMAGE_BASE + 0x8f_55c6).is_some());
        // The looped unpackers (slots 4 and 7): the AEMS module banks loop their samples.
        assert!(
            UNPACK_INIT.find(IMAGE_BASE + 0x8f_4390).is_some() && UNPACK_INIT.find(IMAGE_BASE + 0x8f_1e9b).is_some()
        );
        assert!(FILTER.find(IMAGE_BASE + 0x8f_42f2).is_some() && FILTER.find(IMAGE_BASE + 0x8f_1c50).is_some());
        assert!(FILTER_RESTORE.find(IMAGE_BASE + 0x8f_1e3f).is_some());
        assert!(GETFRAME.find(IMAGE_BASE + 0x8f_42e9).is_some() && GETFRAME.find(IMAGE_BASE + 0x8f_1e36).is_some());
    }

    #[test]
    fn with_local_maps_for_the_call_only() {
        let mut m = crate::Mem::new();
        let (p, v) = super::with_local(&mut m, 16, |m, p| {
            m.w32(p + 12, 7);
            (p, m.r32(p + 12))
        });
        assert_eq!(v, 7);
        assert!(!m.is_mapped(p, 1));
    }
}
