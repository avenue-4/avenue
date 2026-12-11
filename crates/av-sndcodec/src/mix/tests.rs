use super::*;
use crate::mem::IMAGE_BASE;

#[test]
fn register_fills_both_tables() {
    register();
    assert!(FILTER.find(sfamplf::ADDR_AMPLF).is_some());
    assert!(FILTER.find(stretch::ADDR_TIMESTRETCH).is_some());
    assert!(FILTER_RESTORE.find(sfecho::ADDR_ECHORESTORE).is_some());
    assert!(FILTER.find(IMAGE_BASE + 0x8f_0000).is_none());
}

#[test]
fn pull_without_upstream_returns_n_and_with_zero_upstream_none() {
    let mut s = Snd::new();
    let node = s.alloc(0x40, "n");
    assert_eq!(pull(&mut s, node, 7, 0, 0), Some(7));
    // An upstream source asked for 0 frames returns 0: the caller must stop.
    let data = s.alloc(16, "d");
    let src = s.alloc(0x40, "src");
    sfsrc::sfilter_initsource(&mut s, src, data);
    s.w64(node + node::IN1, src);
    let buf = s.alloc(16, "b");
    assert_eq!(pull(&mut s, node, 0, buf, buf), None);
    assert_eq!(pull(&mut s, node, 2, buf, buf), Some(2));
}

#[test]
fn csize_sign_extends() {
    assert_eq!(csize(8), 8);
    assert_eq!(csize(-1), usize::MAX);
}
