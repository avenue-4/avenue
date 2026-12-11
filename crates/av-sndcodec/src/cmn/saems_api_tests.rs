//! Unit tests of saems.c part 2 (S10): the system API over a synthetic EVENTLAYER and module bank
//! built at the binary's layouts (see the layout notes above `mbank`), the swappers, the pointer
//! table wiring and the external regions. Expected values follow the machine code cited in each
//! function's doc comment; `tests/aems_system_orig.rs` checks the same functions bit-exact
//! against the original on the game's data.

use super::*;
use crate::cmn::saemsamb::sndaemsi_addmodulebank;
use crate::dispatch::AEMS_BANKMALLOC;
use crate::globals::{AEMSCOMPINFO, SNDAEMS, SNDGS, sndaems as ga, sndgs};
use crate::mem::IMAGE_BASE;
use crate::test_util::heap;
use std::cell::RefCell;

/// An initialized instance (its initialized flag set) with the library heap.
fn snd() -> Snd {
    let mut s = Snd::new();
    heap(&mut s);
    s.w8(SNDGS + sndgs::INITED, 1);
    crate::cmn::register();
    s
}

/// Number of live memory blocks (the heap header's i32 field).
fn live(s: &Snd) -> i32 {
    s.ri32(s.r64(SNDGS + sndgs::MEMHDR) + 0x1c)
}

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], o: usize, v: i32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

/// The EVENTLAYER: 2 input parameters (bank 5 module 7, components 0x42 [-10, 100] and 0x43
/// [0, 50]), 2 triggers (components 0x41 and 0x43), event 0 (one parameter over both inputs,
/// begin list [trigger 0], kind-1 list [trigger 1], empty end list), event 1 (empty) and one
/// global (input 1).
fn system() -> Vec<u8> {
    let mut b = vec![0u8; 0x200];
    put16(&mut b, 0, 0x1111);
    put16(&mut b, 2, 0x2222);
    put32(&mut b, 4, 0x3333_3333);
    put16(&mut b, 8, 2);
    put16(&mut b, 0xa, 2);
    put16(&mut b, 0xc, 2);
    put16(&mut b, 0xe, 1);
    put32(&mut b, 0x10, 0x40);
    put32(&mut b, 0x14, 0x80);
    put32(&mut b, 0x18, 0xa0);
    put32(&mut b, 0x1c, 0x120);
    for (k, (lo, hi, id)) in [(-10, 100, 0x42), (0, 50, 0x43)].into_iter().enumerate() {
        let o = 0x40 + 24 * k;
        put32(&mut b, o, lo);
        put32(&mut b, o + 4, hi);
        put16(&mut b, o + 8, 5);
        put16(&mut b, o + 0xa, 7);
        put32(&mut b, o + 0xc, id);
        put16(&mut b, o + 0x10, 0x5555);
    }
    for (k, id) in [0x41, 0x43].into_iter().enumerate() {
        let o = 0x80 + 16 * k;
        put16(&mut b, o, 5);
        put16(&mut b, o + 2, 7);
        put32(&mut b, o + 4, id);
    }
    // event 0
    put16(&mut b, 0xa0, 1);
    put16(&mut b, 0xa2, 9);
    put32(&mut b, 0xa4, 0x100);
    put32(&mut b, 0xa8, 0x140);
    put16(&mut b, 0xac, 1);
    put32(&mut b, 0xb0, 0x144);
    put16(&mut b, 0xb4, 1);
    // event 1: all zero
    // parameter reader of event 0: values [0, 1]
    put32(&mut b, 0x100, 0x150);
    put16(&mut b, 0x104, 2);
    put16(&mut b, 0x106, 0x77);
    put32(&mut b, 0x150, 0);
    put32(&mut b, 0x154, 1);
    put32(&mut b, 0x140, 0);
    put32(&mut b, 0x144, 1);
    // the global's reader: [1]
    put32(&mut b, 0x120, 0x160);
    put16(&mut b, 0x124, 1);
    put32(&mut b, 0x160, 1);
    b
}

/// The record size of a component type in the bank data (`_aemscompinfo[type]+9`).
fn recsize(s: &Snd, ty: u8) -> usize {
    s.r8(AEMSCOMPINFO + 16 * u64::from(ty) + 9) as usize
}

/// A version-`ver` module bank, id 5: one timer module (id 7, 2 instances, event 0) with three
/// components (a trigger 0x41 whose one output goes to component 2 input 0, inparams 0x42 and
/// 0x43 with one input each), two MIDI sequence records.
fn bank(s: &Snd, ver: u8) -> Vec<u8> {
    let mut b = vec![0u8; 0x300];
    b[0] = b'A';
    b[1] = b'B';
    b[2] = ver;
    put32(&mut b, 4, 0x300);
    put32(&mut b, 0xc, 1);
    put32(&mut b, 0x10, 0x40);
    put16(&mut b, 0x14, 5);
    put16(&mut b, 0x18, 2);
    put32(&mut b, 0x2c, 0x200);
    // MIDI sequence records (12 bytes): +4 a value, +8 the data offset
    put32(&mut b, 0x204, 111);
    put32(&mut b, 0x208, 0x280);
    put32(&mut b, 0x210, 222);
    put32(&mut b, 0x214, 0x290);
    // the module record
    put16(&mut b, 0x40, 7);
    put16(&mut b, 0x42, 2);
    put16(&mut b, 0x44, 3);
    put16(&mut b, 0x46, 0);
    put32(&mut b, 0x48, 0);
    put32(&mut b, 0x4c, 0x80);
    put32(&mut b, 0x54, 4);
    put32(&mut b, 0x58, 3);
    let mut o = 0x80;
    for (id, ty, nout) in [(0x41, 2u8, 1u8), (0x42, 1, 0), (0x43, 1, 0)] {
        put32(&mut b, o, id);
        b[o + 4] = ty;
        b[o + 5] = 1;
        b[o + 6] = nout;
        if nout != 0 {
            put32(&mut b, o + 8, 0x100);
        }
        o += recsize(s, ty);
    }
    // the connection list of the trigger's output: one link (component 2, input 0)
    put32(&mut b, 0x100, 0x120);
    put16(&mut b, 0x104, 1);
    put16(&mut b, 0x106, 0x99);
    put16(&mut b, 0x120, 2);
    put16(&mut b, 0x122, 0);
    b
}

thread_local! { static MALLOC: RefCell<Vec<(SndPtr, i32, i32)>> = const { RefCell::new(Vec::new()) }; }
const SAME: u64 = 0x7400_0001;
fn same(_: &mut Snd, b: SndPtr, need: i32, size: i32) -> SndPtr {
    MALLOC.with(|m| m.borrow_mut().push((b, need, size)));
    b
}

/// The system and bank 0 loaded (bank data in place). Returns (system, bank data, MODULEBANK).
fn loaded(s: &mut Snd) -> (SndPtr, SndPtr, SndPtr) {
    AEMS_BANKMALLOC.register(SAME, same);
    let sys = s.alloc_bytes(system(), "system");
    assert_eq!(sndaemsi_addsystem(s, sys), 0);
    let b = bank(s, 9);
    let a2 = s.alloc_bytes(b, "bank");
    let name = s.alloc_bytes(b"bk\0".to_vec(), "name");
    assert_eq!(sndaemsi_addmodulebank(s, a2, name, 42, SAME), 0);
    let mb = s.r64(s.r64(SNDAEMS + ga::BANKS));
    (sys, a2, mb)
}

fn md(s: &Snd, mb: SndPtr) -> SndPtr {
    s.r64(mb + mbank::MODULES)
}
fn inst0(s: &Snd, mb: SndPtr) -> SndPtr {
    s.r64(s.r64(s.r64(md(s, mb) + module::INSTTAB)))
}
fn cval(s: &Snd, p: SndPtr, k: u64) -> i32 {
    s.ri32(s.r64(p + inst::COMPS) + comp::SIZE * k + comp::OUT)
}
fn ip(s: &Snd, k: u64) -> SndPtr {
    s.r64(SNDAEMS + ga::INPARAMS) + 24 * k
}
fn tr(s: &Snd, k: u64) -> SndPtr {
    s.r64(SNDAEMS + ga::TRIGGERS) + 16 * k
}
fn ev(s: &Snd, k: u64) -> SndPtr {
    s.r64(SNDAEMS + ga::EVENTS) + 64 * k
}

#[test]
fn swappers_are_no_ops() {
    let mut s = Snd::new();
    let p = s.alloc_bytes((0..0x80u8).collect(), "rec");
    let before = s.bytes(p, 0x80).to_vec();
    let fs: &[fn(&mut Mem, SndPtr)] = &[
        swap_short,
        swap_uint,
        swap_eventlayer,
        swap_inparam,
        swap_trigger,
        swap_event,
        swap_enumlist,
        swap_streamrecord,
        swap_midiseqrecord,
        swap_module,
        swap_aemscompstatic,
        swap_aemscompstaticstategen,
        swap_aemscompstaticcounter,
        swap_aemscompstaticsend,
        swap_aemscompstaticplayer,
        swap_aemscompstaticenvelope,
        swap_envelope,
        swap_aemscompstaticrandom,
        swap_aemscompstatictable,
        swap_aemscompstatictable2,
        swap_aemscompstaticrangetrig,
        swap_aemscompstaticdemux,
        swap_aemscompstaticsubtract,
        swap_aemscompstaticmultiply,
        swap_aemscompstaticdelayline,
        swap_aemscompstaticmaxmin,
        swap_aemscompstaticmux,
        swap_aemscompstaticoscillator,
        swap_aemscompstaticmodulo,
        swap_aemscompstaticwarp,
        swap_aemscompstaticramp,
        swap_aemscompstaticmerge,
        crate::cmn::saemsamb::swap_modulebank,
        crate::mac::enum_list_swap::swap_complink,
        crate::mac::enum_list_swap::swap_connectlist,
    ];
    for f in fs {
        f(&mut s, p);
    }
    swap_int_array(&mut s, p, 8);
    assert_eq!(s.bytes(p, 0x80), &before[..]);
}

#[test]
fn load_enum_list_copies_the_values() {
    let mut s = snd();
    let base = s.alloc_bytes(vec![0; 0x40], "base");
    s.wi32(base, 0x20);
    s.wi16(base + 4, 3);
    s.w16(base + 6, 0xabcd);
    for k in 0..3 {
        s.wi32(base + 0x20 + 4 * k, 10 + k.trunc::<i32>());
    }
    let dst = s.alloc_bytes(vec![0xee; 16], "dst");
    let n = live(&s);
    load_enum_list(&mut s, dst, base, base, 1);
    assert_eq!((s.ri16(dst + 8), s.r16(dst + 0xa)), (3, 0xabcd));
    let v = s.r64(dst);
    assert_eq!((s.ri32(v), s.ri32(v + 4), s.ri32(v + 8)), (10, 11, 12));
    assert_eq!(live(&s), n - 1, "one heap block (the count is kept negative)");
    s.wi16(base + 4, 0);
    load_enum_list(&mut s, dst, base, base, 0);
    assert_eq!((s.r64(dst), s.ri16(dst + 8)), (0, 0));
}

#[test]
fn addsystem_loads_the_event_layer() {
    let mut s = Snd::new();
    heap(&mut s);
    crate::cmn::register();
    let sys = s.alloc_bytes(system(), "system");
    assert_eq!(sndaemsi_addsystem(&mut s, sys), -10, "before init");
    s.w8(SNDGS + sndgs::INITED, 1);
    assert_eq!(sndaemsi_addsystem(&mut s, sys), 0);
    assert_eq!(
        (s.r16(SNDAEMS + ga::F8), s.r16(SNDAEMS + ga::FA), s.r32(SNDAEMS + ga::FC)),
        (0x1111, 0x2222, 0x3333_3333)
    );
    assert_eq!([ga::NINPARAMS, ga::NTRIGGERS, ga::NEVENTS, ga::NGLOBALS].map(|o| s.ri16(SNDAEMS + o)), [2, 2, 2, 1]);
    assert_eq!((s.ri32(SNDAEMS + ga::NEXTID), s.ri32(SNDAEMS + ga::PERIOD)), (0, 10));
    assert_eq!(s.r64(SNDGS + 0x240), ADDR_RESTORE);
    assert_eq!(s.r64(SNDGS + sndgs::CLIENTS), ADDR_TIMERUPDATE);
    assert_eq!(s.r64(SNDAEMS + ga::PLAYER_BANK), crate::cmn::saemsbnk::ADDR_UPDATEPLAYERBANK, "linkbank");
    assert_eq!(s.bytes(ip(&s, 0), 48), s.bytes(sys + 0x40, 48), "input parameters copied");
    assert_eq!(s.bytes(tr(&s, 0), 32), s.bytes(sys + 0x80, 32), "triggers copied");
    let e = ev(&s, 0);
    assert_eq!((s.ri16(e), s.r16(e + 2)), (1, 9));
    let pl = s.r64(e + 8);
    assert_eq!((s.ri16(pl + 8), s.r16(pl + 0xa)), (2, 0x77));
    assert_eq!((s.ri32(s.r64(pl)), s.ri32(s.r64(pl) + 4)), (0, 1));
    assert_eq!((s.ri16(e + 0x18), s.ri32(s.r64(e + 0x10))), (1, 0));
    assert_eq!((s.ri16(e + 0x28), s.ri32(s.r64(e + 0x20))), (1, 1));
    assert_eq!((s.ri16(e + 0x38), s.r64(e + 0x30)), (0, 0));
    let e1 = ev(&s, 1);
    assert_eq!((s.ri16(e1), s.r64(e1 + 8)), (0, 0));
    let gl = s.r64(SNDAEMS + ga::GLOBALLISTS);
    assert_eq!((s.ri16(gl + 8), s.ri32(s.r64(gl))), (1, 1));
    assert_eq!(s.ri32(s.r64(SNDAEMS + ga::GLOBALS)), 0);
    assert!(s.bytes(s.r64(SNDAEMS + ga::BANKS), 0x80).iter().all(|&x| x == 0));
    assert_eq!(s.swapped_enum_lists.len(), 2, "the parameter and global readers, guarded");
}

#[test]
fn resolvemodulebank_builds_modules_and_links_the_system() {
    let mut s = snd();
    MALLOC.with(|m| m.borrow_mut().clear());
    let (_, a2, mb) = loaded(&mut s);
    assert_eq!(MALLOC.with(|m| m.borrow().clone()), vec![(a2, 0x300, 0x300)], "no EA SND banks: the data size");
    assert_eq!((s.r8(mb + mbank::VERSION), s.r16(mb + mbank::ID), s.ri32(mb + mbank::NMODULES)), (9, 5, 1));
    let info = s.r64(mb + mbank::INFO);
    assert_eq!((s.ri32(info), s.ri32(info + 4), s.ri32(info + 0x10)), (-1, -1, 42));
    assert_eq!(s.bytes(s.r64(info + 8), 3), b"bk\0");
    let ms = s.r64(mb + mbank::MIDISEQS);
    assert_eq!((s.ri32(ms), s.ri32(ms + 4), s.r64(ms + 8)), (0, 111, a2 + 0x280));
    assert_eq!((s.ri32(ms + 16 + 4), s.r64(ms + 16 + 8)), (111, a2 + 0x290), "bug kept: the first record's +4");
    let m = md(&s, mb);
    assert_eq!((s.r16(m), s.ri16(m + module::MAXINST), s.ri16(m + module::NCOMP), s.ri32(m + 8)), (7, 2, 3, 0));
    assert_eq!((s.ri32(m + module::NLINKS), s.ri32(m + module::NORDER)), (4, 3));
    let it = s.r64(m + module::INSTTAB);
    assert_eq!((s.r64(s.r64(it)), s.r64(s.r64(it) + 8), s.r16(it + 8)), (0, 0, 0));
    let offs = s.r64(it + 0x10);
    let d2 = i32::from(s.r8(AEMSCOMPINFO + 16 * 2 + 0xa));
    let d1 = i32::from(s.r8(AEMSCOMPINFO + 16 + 0xa));
    assert_eq!((s.ri32(offs), s.ri32(offs + 4), s.ri32(offs + 8)), (0, d2, d2 + d1));
    let sts = s.r64(m + module::STATICS);
    assert_eq!((s.ri32(sts), s.r8(sts + st::TYPE), s.r8(sts + st::NOUT)), (0x41, 2, 1));
    let ol = s.r64(sts + st::OUTS);
    assert_eq!((s.r64(ol), s.ri16(ol + 8), s.r16(ol + 0xa)), (a2 + 0x120, 1, 0x99));
    assert_eq!((s.ri32(sts + 40), s.ri32(sts + 80), s.r64(sts + 40 + st::OUTS)), (0x42, 0x43, 0));
    assert_eq!((s.swapped_comp_links.len(), s.swapped_connection_lists.len()), (1, 1));
    for (k, c) in [(0u64, 1u16), (1, 2)] {
        assert_eq!((s.r16(ip(&s, k) + 0x10), s.r16(ip(&s, k) + 0x14), s.r16(ip(&s, k) + 0x16)), (5, 0, c));
    }
    assert_eq!((s.r16(tr(&s, 0) + 8), s.r16(tr(&s, 0) + 0xc), s.r16(tr(&s, 0) + 0xe)), (5, 0, 0));
    assert_eq!(s.r16(tr(&s, 1) + 0xe), 2);
}

#[test]
fn resolvemodulebank_version_7_uses_20_byte_module_records() {
    let mut s = snd();
    AEMS_BANKMALLOC.register(SAME, same);
    let sys = s.alloc_bytes(system(), "system");
    assert_eq!(sndaemsi_addsystem(&mut s, sys), 0);
    let mut b = bank(&s, 7);
    // a second module record 20 bytes after the first (ncomp 0)
    put32(&mut b, 0xc, 2);
    put16(&mut b, 0x54, 8);
    put16(&mut b, 0x56, 0);
    put16(&mut b, 0x58, 0);
    let a2 = s.alloc_bytes(b, "bank");
    assert_eq!(sndaemsi_addmodulebank(&mut s, a2, 0, 0, SAME), 0);
    let mb = s.r64(s.r64(SNDAEMS + ga::BANKS));
    let m1 = md(&s, mb) + module::SIZE;
    assert_eq!((s.r16(m1), s.r64(m1 + module::STATICS)), (8, 0));
    assert_eq!(s.r64(s.r64(m1 + module::INSTTAB)), 0, "no slots for 0 instances");
    assert_eq!(s.r64(s.r64(mb + mbank::INFO) + 8), 0, "no name");
}

/// A static record of `ty` with the given i32 words stored at the start of its payload,
/// resolved through the jump table.
fn resolved(s: &mut Snd, ty: u8, words: &[i32]) -> (SndPtr, SndPtr) {
    let a2 = s.alloc(0x100, "data");
    let src = a2 + 0x40;
    s.w8(src + 4, ty);
    for (k, &w) in words.iter().enumerate() {
        s.wi32(src + 0xc + 4 * k as u64, w);
    }
    let sp = s.alloc(st::SIZE.wrap::<usize>(), "static");
    s.w8(sp + st::TYPE, ty);
    resolve_static(s, sp, src, a2, 0x1234);
    (sp, a2)
}

#[test]
fn resolve_static_copies_each_types_parameters() {
    let mut s = snd();
    // player: a 16-byte block from the enum list at the data offset, and the module bank in the
    // field following it.
    let a2 = s.alloc(0x100, "data");
    s.wi32(a2 + 0x80, 0x90);
    s.w16(a2 + 0x84, 3);
    s.w16(a2 + 0x86, 0x44);
    let src = a2 + 0x40;
    s.w8(src + 4, 4);
    s.wi32(src + 0xc, 0x80);
    let sp = s.alloc(st::SIZE.wrap::<usize>(), "static");
    s.w8(sp + st::TYPE, 4);
    resolve_static(&mut s, sp, src, a2, 0x1234);
    let b = s.r64(sp + 0x10);
    assert_eq!((s.r64(b), s.ri16(b + 8), s.r16(b + 0xa), s.r64(sp + 0x18)), (a2 + 0x90, 3, 0x44, 0x1234));
    let (sp, _) = resolved(&mut s, 5, &[1, 2, 3, 4]);
    assert_eq!([0x10, 0x14, 0x18, 0x1c].map(|o| s.ri32(sp + o)), [1, 2, 3, 4]);
    let (sp, a2) = resolved(&mut s, 6, &[0x20, 0x0006_0002, 77]);
    assert_eq!((s.r64(sp + 0x10), s.ri16(sp + 0x18), s.r16(sp + 0x1a), s.ri32(sp + 0x1c)), (a2 + 0x20, 2, 6, 77));
    let (sp, _) = resolved(&mut s, 7, &[5, 6, 0x101]);
    assert_eq!((s.ri32(sp + 0x10), s.ri32(sp + 0x14), s.r8(sp + 0x18)), (5, 6, 1));
    let (sp, a2) = resolved(&mut s, 8, &[3, 9, 0x30, 2]);
    assert_eq!((s.ri32(sp + 0x10), s.ri32(sp + 0x14), s.r64(sp + 0x18), s.r8(sp + 0x20)), (3, 9, a2 + 0x30, 2));
    let (sp, _) = resolved(&mut s, 8, &[3, 9, 0, 1]);
    assert_eq!(s.r64(sp + 0x18), 0, "random without a weight table");
    for ty in [9u8, 10, 12, 14, 18, 19, 20, 23, 24] {
        let (sp, _) = resolved(&mut s, ty, &[i32::from(ty) * 3, 99]);
        assert_eq!((s.ri32(sp + 0x10), s.ri32(sp + 0x14)), (i32::from(ty) * 3, 0), "type {ty}");
    }
    for ty in [11u8, 13, 29] {
        let (sp, _) = resolved(&mut s, ty, &[7, 8]);
        assert_eq!((s.ri32(sp + 0x10), s.ri32(sp + 0x14)), (7, 8), "type {ty}");
    }
    for ty in [15u8, 16, 22, 26, 27, 28, 31, 32, 1, 2, 3, 33] {
        let (sp, _) = resolved(&mut s, ty, &[7, 8]);
        assert_eq!(s.ri32(sp + 0x10), 0, "type {ty}: nothing copied");
    }
    let (sp, a2) = resolved(&mut s, 17, &[0x10, 0x0002_0001, 0x0004_0003]);
    assert_eq!(
        (s.r64(sp + 0x10), s.r16(sp + 0x18), s.r16(sp + 0x1a), s.r16(sp + 0x1c), s.r16(sp + 0x1e)),
        (a2 + 0x10, 1, 2, 3, 4)
    );
    let (sp, _) = resolved(&mut s, 21, &[0x0002_0001]);
    assert_eq!((s.r16(sp + 0x10), s.r16(sp + 0x12)), (1, 2));
    let (sp, a2) = resolved(&mut s, 25, &[3, 0x50]);
    assert_eq!((s.ri32(sp + 0x10), s.r64(sp + 0x18)), (3, a2 + 0x50));
    let (sp, a2) = resolved(&mut s, 30, &[0x60, 4, -5, 9, 2]);
    assert_eq!(
        (s.r64(sp + 0x10), s.ri32(sp + 0x18), s.ri32(sp + 0x1c), s.ri32(sp + 0x20), s.ri32(sp + 0x24)),
        (a2 + 0x60, 4, -5, 9, 2)
    );
}

#[test]
fn beginevent_creates_the_instance_and_stuffs_the_parameters() {
    let mut s = snd();
    let (_, _, mb) = loaded(&mut s);
    let e = s.alloc(0x20, "event");
    s.wi32(e, 0);
    s.wi32(e + 4, 500);
    assert_eq!(sndaemsi_beginevent(&mut s, e), 0);
    assert_eq!(s.ri32(SNDAEMS + ga::NEXTID), 1);
    let p = inst0(&s, mb);
    assert_eq!((s.ri32(p + inst::ID), s.r8(p + inst::ACTIVE)), (0, 1));
    assert_eq!(cval(&s, p, 0), 1, "trigger component set");
    assert_eq!(cval(&s, p, 1), 100, "500 clamped to [-10, 100]");
    assert_eq!(cval(&s, p, 2), 0, "the clamped 100 clamped again to 50, then the global (0) restored");
    // a second event with a negative id wraps the counter
    s.wi32(SNDAEMS + ga::NEXTID, -2);
    let r = sndaemsi_beginevent(&mut s, e);
    assert_eq!((r, s.ri32(SNDAEMS + ga::NEXTID)), (-2, 0));
    // event 1 has no triggers: the trigger error (-8) with no parameter stored either
    s.wi32(e, 1);
    assert_eq!(sndaemsi_beginevent(&mut s, e), -8);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sndaemsi_beginevent(&mut s, e), -10);
}

#[test]
fn beginevent_full_module_reports_the_createinstance_error() {
    let mut s = snd();
    let (_, _, mb) = loaded(&mut s);
    let e = s.alloc_bytes(vec![0; 0x20], "event");
    assert_eq!(sndaemsi_beginevent(&mut s, e), 0);
    assert_eq!(sndaemsi_beginevent(&mut s, e), 1);
    // the module holds 2 instances: the third create fails with -9, but the parameter of
    // event 0 is still stored in the matching instances (none with id 2) -> -8 & -9 < 0
    assert_eq!(sndaemsi_stufftrigger(&mut s, 0, 0, 2), -9);
    let _ = mb;
}

#[test]
fn stufftrigger_paths() {
    let mut s = snd();
    let (_, _, mb) = loaded(&mut s);
    let e = s.alloc_bytes(vec![0; 0x20], "event");
    assert_eq!(sndaemsi_beginevent(&mut s, e), 0);
    let p = inst0(&s, mb);
    let c2 = s.r64(p + inst::COMPS) + comp::SIZE * 2 + comp::OUT;
    s.wi32(c2, 0);
    assert_eq!(sndaemsi_stufftrigger(&mut s, 0, 1, 99), -8, "no instance 99");
    assert_eq!(cval(&s, p, 2), 0);
    assert_eq!(sndaemsi_stufftrigger(&mut s, 0, 1, 0), 0);
    assert_eq!(cval(&s, p, 2), 1);
    assert_eq!(sndaemsi_stufftrigger(&mut s, 0, 2, 0), -8, "empty end list");
    // kind 1 with a component 0 trigger does not create
    assert_eq!(sndaemsi_stufftrigger(&mut s, 1, 0, 0), -8, "event 1: empty list");
    // a module of another event: every instance, whatever the id
    let m = md(&s, mb);
    s.wi32(m + 8, 1);
    let c2 = s.r64(p + inst::COMPS) + comp::SIZE * 2 + comp::OUT;
    s.wi32(c2, 0);
    assert_eq!(sndaemsi_stufftrigger(&mut s, 0, 1, 99), 0);
    assert_eq!(cval(&s, p, 2), 1);
}

#[test]
fn stuffparam_and_setglobal_clamp_and_store() {
    let mut s = snd();
    let (_, _, mb) = loaded(&mut s);
    let e = s.alloc_bytes(vec![0; 0x20], "event");
    assert_eq!(sndaemsi_beginevent(&mut s, e), 0);
    let p = inst0(&s, mb);
    assert_eq!(sndaemsi_stuffparam(&mut s, -50, 0, 0, 0), 0);
    assert_eq!((cval(&s, p, 1), cval(&s, p, 2)), (-10, 0), "-50 -> -10 -> 0 (the clamp carried)");
    assert_eq!(sndaemsi_stuffparam(&mut s, 30, 0, 0, 7), -8, "no instance 7 on this event's module");
    let m = md(&s, mb);
    s.wi32(m + 8, 1);
    assert_eq!(sndaemsi_stuffparam(&mut s, 30, 0, 0, 7), 0, "another event's module: every instance");
    assert_eq!((cval(&s, p, 1), cval(&s, p, 2)), (30, 30));
    assert_eq!(sndaemsi_setglobal(&mut s, 0, 999), 0);
    assert_eq!((cval(&s, p, 2), s.ri32(s.r64(SNDAEMS + ga::GLOBALS))), (50, 50));
    assert_eq!(sndaemsi_setglobal(&mut s, 1, 5), -8);
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sndaemsi_setglobal(&mut s, 0, 5), -10);
}

#[test]
fn endevent_stuffs_and_fires_the_end_list() {
    let mut s = snd();
    let (_, _, mb) = loaded(&mut s);
    let e = s.alloc_bytes(vec![0; 0x20], "event");
    assert_eq!(sndaemsi_beginevent(&mut s, e), 0);
    s.wi32(e + 4, 20);
    assert_eq!(sndaemsi_endevent(&mut s, 0, e), 0);
    let p = inst0(&s, mb);
    assert_eq!((cval(&s, p, 1), cval(&s, p, 2)), (20, 20));
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sndaemsi_endevent(&mut s, 0, e), -10);
}

#[test]
fn removemodulebank_unresolves_and_frees() {
    let mut s = snd();
    let sys = s.alloc_bytes(system(), "system");
    assert_eq!(sndaemsi_addsystem(&mut s, sys), 0);
    let before = live(&s);
    AEMS_BANKMALLOC.register(SAME, same);
    let b = bank(&s, 9);
    let r = sndaems_addmodulebank_bytes(&mut s, b, Some(b"x"), 0, SAME);
    assert_eq!(r, 0);
    let region = s.aems_external[&Some(0)];
    let e = s.alloc_bytes(vec![0; 0x20], "event");
    assert_eq!(sndaemsi_beginevent(&mut s, e), 0);
    assert_eq!(sndaemsi_removemodulebank(&mut s, 0), 0);
    assert_eq!(live(&s), before, "every block of the bank and its instance freed");
    assert_eq!(s.r64(s.r64(SNDAEMS + ga::BANKS)), 0);
    assert_eq!((s.r16(ip(&s, 0) + 0x10), s.r16(ip(&s, 1) + 0x10)), (0xffff, 0xffff));
    assert_eq!((s.r16(tr(&s, 0) + 8), s.r16(tr(&s, 1) + 8)), (0xffff, 0xffff));
    assert!(s.aems_external.is_empty() && !s.is_mapped(region, 1), "the external region released");
    assert_eq!(sndaemsi_stuffparam(&mut s, 1, 0, 0, 0), -8, "no bank any more");
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sndaemsi_removemodulebank(&mut s, 0), -10);
}

#[test]
fn removesystem_removes_banks_through_the_table_and_frees() {
    let mut s = snd();
    let n0 = live(&s);
    assert_eq!(sndaems_addsystem_bytes(&mut s, system()), 0);
    let region = s.aems_external[&None];
    AEMS_BANKMALLOC.register(SAME, same);
    let b = bank(&s, 9);
    assert_eq!(sndaems_addmodulebank_bytes(&mut s, b.clone(), None, 0, SAME), 0);
    assert_eq!(sndaems_addmodulebank_bytes(&mut s, b, None, 0, SAME), 1, "the next free slot");
    // The guards are reset by each load: the second copy is swapped (once) again.
    assert_eq!((s.swapped_comp_links.len(), s.swapped_connection_lists.len()), (1, 1));
    assert_eq!(sndaemsi_removesystem(&mut s), 0);
    assert_eq!(live(&s), n0, "everything freed");
    for o in [ga::BANKS, ga::GLOBALS, ga::GLOBALLISTS, ga::EVENTS, ga::TRIGGERS, ga::INPARAMS] {
        assert_eq!(s.r64(SNDAEMS + o), 0, "{o:#x}");
    }
    assert_eq!(s.ri8(SNDGS + sndgs::NCLIENTS), 0, "the timer client removed");
    assert!(s.aems_external.is_empty() && !s.is_mapped(region, 1));
    assert_eq!(sndaemsi_removesystem(&mut s), 0, "nothing loaded");
    s.w8(SNDGS + sndgs::INITED, 0);
    assert_eq!(sndaemsi_removesystem(&mut s), -10);
}

#[test]
fn addmodulebank_copy_path_and_errors() {
    fn other(s: &mut Snd, b: SndPtr, _: i32, _: i32) -> SndPtr {
        let n = s.alloc(0x400, "copy");
        MALLOC.with(|m| m.borrow_mut().push((b, 0, 0)));
        n
    }
    const OTHER: u64 = 0x7400_0002;
    AEMS_BANKMALLOC.register(OTHER, other);
    let mut s = Snd::new();
    heap(&mut s);
    crate::cmn::register();
    let b = bank(&s, 9);
    let a2 = s.alloc_bytes(b, "bank");
    assert_eq!(sndaemsi_addmodulebank(&mut s, a2, 0, 0, OTHER), -10, "before init");
    s.w8(SNDGS + sndgs::INITED, 1);
    let sys = s.alloc_bytes(system(), "system");
    assert_eq!(sndaemsi_addsystem(&mut s, sys), 0);
    assert_eq!(sndaemsi_addmodulebank(&mut s, a2, 0, 0, OTHER), 0);
    let mb = s.r64(s.r64(SNDAEMS + ga::BANKS));
    let ms = s.r64(mb + mbank::MIDISEQS);
    let nb = s.r64(ms + 8) - 0x280;
    assert_ne!(nb, a2);
    assert_eq!(s.bytes(nb, 0x300), s.bytes(a2, 0x300), "the module part (all of it: no EA SND banks) copied");
    // all 16 slots used: the 17th bank goes to slot 16 (bug kept), past the table
    let t = s.r64(SNDAEMS + ga::BANKS);
    for k in 0..16 {
        s.w64(t + 8 * k, 0x1000 + k);
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sndaemsi_addmodulebank(&mut s, a2, 0, 0, OTHER)));
    if let Ok(r) = r {
        assert_eq!(r, 16);
    }
}

#[test]
fn pointer_table_slots_hold_the_ported_entry_points() {
    let s = snd();
    let slots = [
        (SNDAEMS_ADDMODULEBANK, crate::cmn::saemsamb::ADDR_ADDMODULEBANK),
        (SNDAEMS_REMOVESYSTEM, IMAGE_BASE + 0x8e_9206),
        (SNDAEMS_ADDSYSTEM, IMAGE_BASE + 0x8e_8c17),
        (SNDAEMS_REMOVEMODULEBANK, IMAGE_BASE + 0x8e_a194),
        (SNDAEMS_BEGINEVENT, IMAGE_BASE + 0x8e_a4fd),
        (SNDAEMS_ENDEVENT, IMAGE_BASE + 0x8e_ab6b),
        (SNDAEMS_SETGLOBAL, IMAGE_BASE + 0x8e_a9d6),
    ];
    for (slot, f) in slots {
        assert_eq!(s.r64(slot), f, "{slot:#x}");
    }
    assert_eq!(s.r64(IMAGE_BASE + 0xb2_0670), 0, "the unnamed slot");
    assert!(AEMS_ADDBANK.find(s.r64(SNDAEMS_ADDMODULEBANK)).is_some());
    assert!(AEMS_VOID.find(s.r64(SNDAEMS_REMOVESYSTEM)).is_some());
    assert!(AEMS_EVENT.find(s.r64(SNDAEMS_ADDSYSTEM)).is_some());
    assert!(AEMS_INT.find(s.r64(SNDAEMS_REMOVEMODULEBANK)).is_some());
    assert!(AEMS_EVENT.find(s.r64(SNDAEMS_BEGINEVENT)).is_some());
    assert!(AEMS_INT_PTR.find(s.r64(SNDAEMS_ENDEVENT)).is_some());
    assert!(AEMS_INT_INT.find(s.r64(SNDAEMS_SETGLOBAL)).is_some());
    assert!(RESTORE_HOOK.find(ADDR_RESTORE).is_some());
}

thread_local! { static CALLED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
fn note(x: String) {
    CALLED.with(|c| c.borrow_mut().push(x));
}

#[test]
fn entry_points_call_through_the_slots() {
    fn v(_: &mut Snd) -> i32 {
        note("void".into());
        1
    }
    fn p(_: &mut Snd, a: SndPtr) -> i32 {
        note(format!("ptr {a:#x}"));
        2
    }
    fn i(_: &mut Snd, a: i32) -> i32 {
        note(format!("int {a}"));
        3
    }
    fn ip_(_: &mut Snd, a: i32, b: SndPtr) -> i32 {
        note(format!("intptr {a} {b:#x}"));
        4
    }
    fn ii(_: &mut Snd, a: i32, b: i32) -> i32 {
        note(format!("intint {a} {b}"));
        5
    }
    fn ab(_: &mut Snd, a: SndPtr, b: SndPtr, c: i32, d: u64) -> i32 {
        note(format!("bank {a:#x} {b:#x} {c} {d:#x}"));
        6
    }
    AEMS_VOID.register(0x7500_0001, v);
    AEMS_EVENT.register(0x7500_0002, p);
    AEMS_INT.register(0x7500_0003, i);
    AEMS_INT_PTR.register(0x7500_0004, ip_);
    AEMS_INT_INT.register(0x7500_0005, ii);
    AEMS_ADDBANK.register(0x7500_0006, ab);
    let mut s = snd();
    for (slot, f) in [
        (SNDAEMS_REMOVESYSTEM, 1u64),
        (SNDAEMS_ADDSYSTEM, 2),
        (SNDAEMS_BEGINEVENT, 2),
        (SNDAEMS_REMOVEMODULEBANK, 3),
        (SNDAEMS_ENDEVENT, 4),
        (SNDAEMS_SETGLOBAL, 5),
        (SNDAEMS_ADDMODULEBANK, 6),
    ] {
        s.w64(slot, 0x7500_0000 + f);
    }
    assert_eq!(sndaems_removesystem(&mut s), 1);
    assert_eq!(sndaems_addsystem(&mut s, 0x10), 2);
    assert_eq!(sndaems_beginevent(&mut s, 0x20), 2);
    assert_eq!(sndaems_removemodulebank(&mut s, 3), 3);
    assert_eq!(sndaems_endevent(&mut s, 4, 0x40), 4);
    assert_eq!(sndaems_setglobal(&mut s, 5, -5), 5);
    assert_eq!(sndaems_addmodulebank(&mut s, 0x60, 0x70, 6, 0x80), 6);
    sndaemsi_restore(&mut s);
    assert_eq!(
        CALLED.with(|c| c.borrow().clone()),
        ["void", "ptr 0x10", "ptr 0x20", "int 3", "intptr 4 0x40", "intint 5 -5", "bank 0x60 0x70 6 0x80", "void",]
    );
}

#[test]
fn restore_hook_removes_the_system() {
    let mut s = snd();
    let (_, _, _) = loaded(&mut s);
    assert_eq!(s.r64(SNDGS + 0x240), ADDR_RESTORE);
    RESTORE_HOOK.get(ADDR_RESTORE)(&mut s);
    assert_eq!(s.r64(SNDAEMS + ga::BANKS), 0, "removesystem ran through _SNDAEMS_removesystem");
}

#[test]
fn bytes_wrappers_release_on_failure() {
    let mut s = Snd::new();
    heap(&mut s);
    crate::cmn::register();
    let n = s.region_count();
    assert_eq!(sndaems_addsystem_bytes(&mut s, system()), -10);
    assert_eq!(sndaems_addmodulebank_bytes(&mut s, vec![0; 0x40], Some(b"n"), 0, SAME), -10);
    assert!(s.aems_external.is_empty());
    assert_eq!(s.region_count(), n, "the regions mapped for the failed calls are gone");
}
