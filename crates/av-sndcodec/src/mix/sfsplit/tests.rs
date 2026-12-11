use super::*;
use crate::mix::testutil::*;

#[test]
fn pulls_once_then_hands_out_the_copy() {
    let (mut s, heap) = snd_with_heap();
    let st = s.alloc(0x48, "split");
    assert_eq!(sfilter_createsplit(&mut s, st), 0);
    assert_eq!((s.r64(st), s.r64(st + 8)), (ADDR_SPLITTER, ADDR_SPLITRESTORE));
    assert_eq!((s.r32(st + 0x40), s.r16(st + 0x44), s.r16(st + 0x46)), (0, 0, 1));
    source_into(&mut s, st, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let a = s.alloc(16, "a");
    let o1 = s.alloc(16, "o1");
    let o2 = s.alloc(16, "o2");
    assert_eq!(sfilter_splitter(&mut s, st, 3, a, o1, 0), 3);
    assert_eq!(read_floats(&s, o1, 3), vec![1.0, 2.0, 3.0]);
    assert_eq!((s.r16(st + 0x44), s.r16(st + 0x46)), (0, 0));
    // Second consumer: the copy, no pull.
    assert_eq!(sfilter_splitter(&mut s, st, 3, a, o2, 0), 3);
    assert_eq!(read_floats(&s, o2, 3), vec![1.0, 2.0, 3.0]);
    assert_eq!(s.r16(st + 0x44), 1);
    // Next round: when that flag is set, do a fresh pull.
    assert_eq!(sfilter_splitter(&mut s, st, 3, a, o1, 0), 3);
    assert_eq!(read_floats(&s, o1, 3), vec![4.0, 5.0, 6.0]);
    assert_eq!(s.ri32(heap + 0x1c), -1);
    sfilter_splitrestore(&mut s, st);
    assert_eq!(s.ri32(heap + 0x1c), 0);
    // A zero pull returns 0 and leaves the flag set.
    let st2 = s.alloc(0x48, "split2");
    sfilter_createsplit(&mut s, st2);
    source_into(&mut s, st2, &[]);
    assert_eq!(sfilter_splitter(&mut s, st2, 0, a, o1, 0), 0);
    assert_eq!(s.r16(st2 + 0x46), 1);
}
