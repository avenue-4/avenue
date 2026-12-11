use super::*;
use crate::dispatch::{FILTER_RESTORE, GETFRAME};
use crate::test_util::heap;

fn drv(s: &mut Snd, n: usize) -> SndPtr {
    let t = s.alloc(n * dv::SIZE.wrap::<usize>(), "drv voices");
    s.w64(SNDDRV + snddrv::VOICES, t);
    t
}

fn gf(m: &Mem, p: SndPtr) -> i32 {
    m.ri32(p) + 1000
}
fn restore_mark(s: &mut Snd, n: SndPtr) {
    let c = s.r32(n + 0x34);
    s.w32(n + 0x34, c + 1);
}

#[test]
fn getframe_and_settimemult() {
    let mut s = Snd::new();
    let t = drv(&mut s, 3);
    let node = s.alloc(0x10, "node");
    s.wi16(node + 2, 2);
    assert_eq!(sfilter_dynrvgetframe(&s, node), -1, "no query: -1");
    GETFRAME.register(0x7300_0001, gf);
    s.w64(node + 8, 0x7300_0001);
    let un = s.alloc(8, "un");
    s.wi32(un, 7);
    s.w64(t + 2 * dv::SIZE + dv::UNPACK, un);
    assert_eq!(sfilter_dynrvgetframe(&s, node), 1007);
    // no stretch node: nothing happens
    sfilter_dynrvsettimemult(&mut s, node, 0x2000);
    let st = s.alloc(0x1848, "st");
    s.w64(t + 2 * dv::SIZE + dv::STRETCH, st);
    let before = s.bytes(st, 0x1848).to_vec();
    sfilter_dynrvsettimemult(&mut s, node, 0x2000);
    assert_ne!(s.bytes(st, 0x1848), &before[..], "the ratio reaches the stretch state");
}

#[test]
fn stop_frees_all_but_the_embedded_nodes() {
    let mut s = Snd::new();
    heap(&mut s);
    let t = drv(&mut s, 2);
    let base = t + dv::SIZE;
    let node = base + dv::DYNRV;
    s.wi16(node + 2, 1);
    sfilter_dynrvstop(&mut s, node); // empty chain: no-op
    FILTER_RESTORE.register(0x7300_0002, restore_mark);
    let a = sndmemi_allocz(&mut s, 0x40);
    let b = sndmemi_allocz(&mut s, 0x40);
    s.w64(a + 8, 0x7300_0002);
    // chain: a -> b
    s.w64(base + dv::CHAIN, a);
    s.w64(a + 0x10, base + dv::NODE);
    s.w64(base + dv::NODE + 0x10, b);
    s.w64(b + 0x10, base + dv::DYNRV);
    s.w64(base + dv::DYNRV + 0x10, 0);
    s.w64(base + dv::DYNRV + 8, 0);
    let free0 = s.clone();
    sfilter_dynrvstop(&mut s, node);
    assert_eq!(s.r64(base + dv::CHAIN), 0);
    assert_eq!(s.r32(a + 0x34), 1, "a's restore ran once");
    // a and b went back to the heap: allocating again reuses them
    let c = sndmemi_allocz(&mut s, 0x40);
    assert!(c == a || c == b, "freed blocks are reused ({c:#x})");
    drop(free0);
}

#[test]
fn init_builds_unpack_ft16_and_stretch() {
    let mut s = crate::test_util::snd_mixer();
    heap(&mut s);
    let mp = s.alloc(16, "mixparams");
    s.w32(mp, 22050);
    s.w8(mp + 4, 4);
    s.w8(mp + 5, 1);
    crate::mix::smixer::mix_create(&mut s, mp);
    let t = drv(&mut s, 2);
    let base = t + dv::SIZE;
    let node = base + dv::DYNRV;
    let data = s.alloc_bytes(vec![0x10; 4096], "pcm");
    let p = s.alloc(0x28, "params");
    s.wi16(p + 2, 1);
    s.w8(p + 4, 9); // 8-bit pcm
    s.wi32(p + 0x10, 1000);
    s.w64(p + 0x18, data);
    assert_eq!(sfilter_dynrvinit(&mut s, node, p), 1);
    assert_eq!(s.ri16(node + 2), 1);
    let un = s.r64(base + dv::UNPACK);
    let ft = s.r64(base + dv::FT16);
    assert!(un != 0 && ft != 0);
    assert_eq!(s.r64(base + dv::STRETCH), 0, "no header: no stretch");
    assert_eq!((s.r16(un + 0x30), s.r16(ft + 0x30)), (5, 1));
    let head = s.r64(base + dv::CHAIN);
    assert!(head == un || head == ft, "both nodes are linked");
    sfilter_dynrvstop(&mut s, node);
    assert_eq!(s.r64(base + dv::CHAIN), 0);
}
