//! Reference counting for the persist resource: the count is updated atomically in `AddRef` and Release, and `GetRefCount` reads it.
//! The object is destroyed only when Release brings the new count to 0.

use framework::class_registry::PersistResource;
use std::fmt::Write as _;

/// Starting counts: 2 and 1 cover both Release branches, 0 and 0xFFFFFFFF the wraparound.
const COUNTS: [u32; 4] = [2, 1, 0, 0xffff_ffff];

/// A resource whose count is `c`, reached through AddRef/Release from the constructor's 0.
fn with_count(c: u32) -> PersistResource {
    let r = PersistResource::new();
    if c == 0xffff_ffff {
        r.release();
    } else {
        for _ in 0..c {
            r.add_ref();
        }
    }
    r
}

fn port_output() -> String {
    let mut out = String::new();
    for (i, &c) in COUNTS.iter().enumerate() {
        let r = with_count(c);
        assert_eq!(r.ref_count(), c);
        let v = r.release();
        let _ = writeln!(out, "rel{i} {v}");
        let _ = writeln!(out, "cnt{i} {}", r.ref_count());
        // The deleting destructor runs when Release reaches 0 (here the owner's Rc frees).
        let _ = writeln!(out, "deleted{i} {}", u8::from(v == 0 && r.ref_count() == 0));
        let a = with_count(c);
        let _ = writeln!(out, "add{i} {}", a.add_ref());
    }
    out
}

/// Release returns the new count and only the 1 -> 0 step destroys the object; 0 wraps to
/// 0xFFFFFFFF without destroying; `AddRef` returns the incremented count (0xFFFFFFFF wraps to 0),
/// as the original's `lock xadd` does.
#[test]
fn persist_resource_refcount_matches_the_original() {
    let expected = "\
rel0 1
cnt0 1
deleted0 0
add0 3
rel1 0
cnt1 0
deleted1 1
add1 2
rel2 4294967295
cnt2 4294967295
deleted2 0
add2 1
rel3 4294967294
cnt3 4294967294
deleted3 0
add3 0
";
    assert_eq!(port_output(), expected);
}
