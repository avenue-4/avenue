//! source/snd/dev/mix/sfilter.c: the filter graph bookkeeping (node header in [`super`]).

use super::node;
use crate::mem::{Mem, SndPtr};

/// Inserts `f` into the list at `*list`, linking through the forward and back link fields, before the first node whose u16 order key is `>=` `f`'s key.
/// Into an empty list, `f` becomes the head with its forward link set to null; its back link is left untouched.
pub fn sfilter_add(m: &mut Mem, list: SndPtr, f: SndPtr) {
    let head = m.r64(list);
    let mut prev: SndPtr = 0;
    if head == 0 {
        m.w64(f + node::IN1, 0);
    } else {
        let key = m.r16(f + node::ORDER);
        let mut cur = head;
        loop {
            if m.r16(cur + node::ORDER) >= key {
                m.w64(f + node::IN1, cur);
                m.w64(cur + node::OUT1, f);
                break;
            }
            let next = m.r64(cur + node::IN1);
            prev = cur;
            if next == 0 {
                m.w64(f + node::IN1, 0);
                break;
            }
            cur = next;
        }
    }
    if prev == 0 {
        m.w64(list, f);
    } else {
        m.w64(prev + node::IN1, f);
        m.w64(f + node::OUT1, prev);
    }
}

/// Unlinks `f` from the list at `*list`. If `f` is the head, its successor becomes the new head. Otherwise its predecessor takes over its forward link, and its successor's back link points to that predecessor.
/// A node not in the list is left alone. Quirk preserved: an empty list is still read through, so a null head is dereferenced.
pub fn sfilter_remove(m: &mut Mem, list: SndPtr, f: SndPtr) {
    let head = m.r64(list);
    if head == f {
        let n = m.r64(f + node::IN1);
        m.w64(list, n);
        return;
    }
    let mut prev = head;
    let mut cur = m.r64(prev + node::IN1);
    while cur != f && cur != 0 {
        prev = cur;
        cur = m.r64(prev + node::IN1);
    }
    if cur == 0 {
        return;
    }
    let n = m.r64(f + node::IN1);
    if n != 0 {
        m.w64(n + node::OUT1, prev);
    }
    m.w64(prev + node::IN1, n);
}

/// Connects output port `out` (1 or 2) of `a` to input port `inp` (1 or 2) of `b`. Each side's link field points at the other, and `b` records `out` as the port it passes when it is pulled.
/// Returns -1 with nothing changed when the input is already taken or a port is not 1 or 2; otherwise returns 0.
pub fn sfilter_connect(m: &mut Mem, a: SndPtr, b: SndPtr, out: i32, inp: i32) -> i32 {
    let (out_off, port) = match out {
        1 => (node::OUT1, 1u8),
        2 => (node::OUT2, 2),
        _ => return -1,
    };
    let in_off = match inp {
        1 => node::IN1,
        2 => node::IN2,
        _ => return -1,
    };
    if m.r64(b + in_off) != 0 {
        return -1;
    }
    m.w64(a + out_off, b);
    m.w64(b + in_off, a);
    m.w8(b + node::PORT, port);
    0
}

#[cfg(test)]
mod tests;
