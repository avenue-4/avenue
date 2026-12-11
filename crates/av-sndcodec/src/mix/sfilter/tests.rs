#[test]
fn remove_unlinks_head_middle_and_tail() {
    let mut m = Mem::new();
    let list = m.alloc(8, "list");
    let n: Vec<SndPtr> = (0..3)
        .map(|k| {
            let p = m.alloc(0x38, "n");
            m.w16(p + node::ORDER, k);
            p
        })
        .collect();
    for &p in &n {
        sfilter_add(&mut m, list, p);
    }
    let walk = |m: &Mem| {
        let mut v = vec![];
        let mut c = m.r64(list);
        while c != 0 {
            v.push(c);
            c = m.r64(c + node::IN1);
        }
        v
    };
    assert_eq!(walk(&m), n);
    // Middle: the predecessor skips it, the successor points back to the predecessor.
    sfilter_remove(&mut m, list, n[1]);
    assert_eq!(walk(&m), vec![n[0], n[2]]);
    assert_eq!(m.r64(n[2] + node::OUT1), n[0]);
    // Not in the list: nothing.
    sfilter_remove(&mut m, list, n[1]);
    assert_eq!(walk(&m), vec![n[0], n[2]]);
    // Head: its successor becomes the head (its link is left as it was).
    sfilter_remove(&mut m, list, n[0]);
    assert_eq!(walk(&m), vec![n[2]]);
    assert_eq!(m.r64(n[2] + node::OUT1), n[0]);
    sfilter_remove(&mut m, list, n[2]);
    assert_eq!(m.r64(list), 0);
    // Bug kept: an empty list is read through.
    let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sfilter_remove(&mut m, list, n[0])));
    assert!(e.is_err());
}

use super::*;

fn nodes(m: &mut Mem, keys: &[u16]) -> Vec<SndPtr> {
    keys.iter()
        .map(|k| {
            let n = m.alloc(0x40, "n");
            m.w16(n + 0x30, *k);
            n
        })
        .collect()
}

fn walk(m: &Mem, list: SndPtr) -> Vec<u16> {
    let mut v = vec![];
    let mut p = m.r64(list);
    while p != 0 {
        v.push(m.r16(p + 0x30));
        p = m.r64(p + 0x10);
    }
    v
}

#[test]
fn add_keeps_order_and_back_links() {
    let mut m = Mem::new();
    let list = m.alloc(8, "list");
    let n = nodes(&mut m, &[5, 2, 9, 5, 1]);
    m.w64(n[0] + 0x20, 0xdead);
    sfilter_add(&mut m, list, n[0]);
    assert_eq!(m.r64(n[0] + 0x20), 0xdead, "first node's back link untouched");
    sfilter_add(&mut m, list, n[1]);
    assert_eq!(m.r64(n[0] + 0x20), n[1]);
    sfilter_add(&mut m, list, n[2]);
    assert_eq!(m.r64(n[2] + 0x20), n[0]);
    assert_eq!(m.r64(n[2] + 0x10), 0);
    sfilter_add(&mut m, list, n[3]);
    // Equal key: inserted before the existing 5.
    assert_eq!(m.r64(n[1] + 0x10), n[3]);
    assert_eq!(m.r64(n[3] + 0x10), n[0]);
    sfilter_add(&mut m, list, n[4]);
    assert_eq!(m.r64(list), n[4]);
    assert_eq!(walk(&m, list), vec![1, 2, 5, 5, 9]);
}

#[test]
fn connect_all_ports_and_refusals() {
    let mut m = Mem::new();
    let n = nodes(&mut m, &[0, 0, 0]);
    let (a, b, c) = (n[0], n[1], n[2]);
    assert_eq!(sfilter_connect(&mut m, a, b, 1, 1), 0);
    assert_eq!((m.r64(a + 0x20), m.r64(b + 0x10), m.r8(b + 0x32)), (b, a, 1));
    assert_eq!(sfilter_connect(&mut m, c, b, 2, 1), -1, "input 1 taken");
    assert_eq!(sfilter_connect(&mut m, c, b, 2, 2), 0);
    assert_eq!((m.r64(c + 0x28), m.r64(b + 0x18), m.r8(b + 0x32)), (b, c, 2));
    assert_eq!(sfilter_connect(&mut m, a, b, 1, 2), -1, "input 2 taken");
    assert_eq!(sfilter_connect(&mut m, a, c, 1, 2), 0);
    assert_eq!((m.r64(a + 0x20), m.r64(c + 0x18), m.r8(c + 0x32)), (c, a, 1));
    assert_eq!(sfilter_connect(&mut m, b, c, 2, 1), 0);
    assert_eq!((m.r64(b + 0x28), m.r64(c + 0x10), m.r8(c + 0x32)), (c, b, 2));
    assert_eq!(sfilter_connect(&mut m, a, c, 3, 1), -1);
    assert_eq!(sfilter_connect(&mut m, a, c, 1, 0), -1);
}
