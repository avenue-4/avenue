//! The creation-serial registry (`framework::libcxx::create_stamped`, `creation_serial_of`).
//!
//! The original orders some sets by object pointer, and in its reference runs a later object lies
//! above every earlier one, so those sets follow creation order. The port reproduces that order with a
//! serial stamped on each object when it is built and read back from the object's address.

use std::rc::Rc;

use framework::libcxx::{create_stamped, creation_serial_of, next_creation_serial, stamp_creation};

fn address<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

/// Behaviour: objects built one after the other carry increasing serials, and the serial is taken
/// before the constructor runs, so an object its constructor builds comes after it (the original
/// allocates an object before running its constructor).
#[test]
fn objects_are_stamped_in_creation_order() {
    let mut inner = None;
    let outer = create_stamped(|| {
        inner = Some(create_stamped(|| Rc::new(1u64)));
        Rc::new(2u64)
    });
    let inner = inner.expect("built by the outer constructor");
    let later = create_stamped(|| Rc::new(3u64));
    let (o, i, l) = (
        creation_serial_of(address(&outer)).expect("outer stamped"),
        creation_serial_of(address(&inner)).expect("inner stamped"),
        creation_serial_of(address(&later)).expect("later stamped"),
    );
    assert!(o < i && i < l, "outer {o} < inner {i} < later {l}");
    assert_eq!(creation_serial_of(address(&Rc::new(4u64))), None, "never stamped");
}

/// Behaviour: stamping a live object again keeps its first serial.
#[test]
fn a_live_object_keeps_its_first_serial() {
    let obj = create_stamped(|| Rc::new([0u8; 24]));
    let first = creation_serial_of(address(&obj)).expect("stamped");
    stamp_creation(&obj, next_creation_serial());
    assert_eq!(creation_serial_of(address(&obj)), Some(first));
}

/// Behaviour: a dropped object's address answers no serial, and an object later allocated at the same
/// address gets its own, later serial, never the dropped object's. Many objects of the same size are
/// built (enough to prune the registry) so the allocator gets the chance to reuse the address.
#[test]
fn a_reused_address_never_inherits_a_dropped_objects_serial() {
    let dropped = create_stamped(|| Rc::new([7u64; 5]));
    let at = address(&dropped);
    let old = creation_serial_of(at).expect("stamped");
    drop(dropped);
    assert_eq!(creation_serial_of(at), None, "a dropped object has no serial");
    let mut live = Vec::new();
    // Whether the allocator reuses the address is up to it; whenever it does, the newcomer is checked.
    for k in 0..4096u64 {
        let serial = next_creation_serial();
        let obj = Rc::new([k; 5]);
        stamp_creation(&obj, serial);
        assert_eq!(creation_serial_of(address(&obj)), Some(serial), "each object answers its own serial");
        if address(&obj) == at {
            assert!(serial > old, "the newcomer at a reused address is later: {serial} > {old}");
        }
        // Dropping most of them gives the registry dead entries to prune.
        if k % 4 == 0 {
            live.push(obj);
        }
    }
    assert!(live.iter().all(|o| creation_serial_of(address(o)).is_some()), "live objects keep their serials");
}
