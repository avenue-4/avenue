//! source/snd/dev/cmn/slinklst.c

use crate::mem::{Mem, SndPtr};

/// Pushes `node` onto the head of the list. The list tracks its head, tail and count; each node has `next` and `prev` links that are updated to splice it in.
pub fn sndlinki_push(m: &mut Mem, list: SndPtr, node: SndPtr) {
    let head = m.r64(list);
    m.w64(node, head);
    m.w64(node + 8, 0);
    m.w64(if head == 0 { list + 8 } else { head + 8 }, node);
    m.w64(list, node);
    let c = m.r32(list + 0x10).wrapping_add(1);
    m.w32(list + 0x10, c);
}

/// Unlinks and returns the head node, or `0` if the list is empty.
pub fn sndlinki_pop(m: &mut Mem, list: SndPtr) -> SndPtr {
    let head = m.r64(list);
    if head == 0 {
        return 0;
    }
    let next = m.r64(head);
    m.w64(list, next);
    m.w64(if next == 0 { list + 8 } else { next + 8 }, 0);
    let c = m.r32(list + 0x10).wrapping_sub(1);
    m.w32(list + 0x10, c);
    head
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn push_pop_lifo() {
        let mut m = Mem::new();
        let l = m.alloc(0x18, "list");
        let a = m.alloc(0x10, "a");
        let b = m.alloc(0x10, "b");
        assert_eq!(sndlinki_pop(&mut m, l), 0);
        sndlinki_push(&mut m, l, a);
        assert_eq!((m.r64(l), m.r64(l + 8), m.r32(l + 0x10)), (a, a, 1));
        sndlinki_push(&mut m, l, b);
        assert_eq!((m.r64(l), m.r64(l + 8), m.r64(b), m.r64(a + 8), m.r32(l + 0x10)), (b, a, a, b, 2));
        assert_eq!(sndlinki_pop(&mut m, l), b);
        assert_eq!((m.r64(l), m.r64(a + 8), m.r32(l + 0x10)), (a, 0, 1));
        assert_eq!(sndlinki_pop(&mut m, l), a);
        assert_eq!((m.r64(l), m.r64(l + 8), m.r32(l + 0x10)), (0, 0, 0));
    }
}
