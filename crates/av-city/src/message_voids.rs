//! The voids of the load/save messages: the registry of the objects whose addresses a message carries.
//! Moved here from `avenue::view3_d_win` during the avenue split: the app (`SaveCity`, `LoadCity`) registers, the city and the 3D view read, and this is the lowest of the three crates; `view3_d_win` re-exports it.

use av_iface::*;
use framework::message2::Message2;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

// Message voids are raw pointers, so a message only carries the address (u64). Whoever puts a segment or variant in a message registers it here (a Weak, keyed by the address), and the receiver gets the Rc back.
// Only memory safety differs; the objects are the same.
thread_local! {
    static MESSAGE_SEGMENTS: RefCell<Vec<(u64, Weak<dyn PersistDBSegment>)>> = const { RefCell::new(Vec::new()) };
    static MESSAGE_VARIANTS: RefCell<Vec<(u64, Weak<dyn VariantInterface>)>> = const { RefCell::new(Vec::new()) };
    static MESSAGE_STRINGS: RefCell<Vec<(u64, Weak<av_iface::EngineString>)>> = const { RefCell::new(Vec::new()) };
}

/// Registers a string that goes in a message void (the `SaveCity` temp and save paths): returns the address.
pub fn register_message_string(v: &Rc<av_iface::EngineString>) -> u64 {
    MESSAGE_STRINGS.with(|l| void_register(l, v))
}

/// Reads void `n` as a string (the city's message handler reads void 3 this way): null is None.
pub fn message_string(m: &dyn Message2, n: usize) -> Option<Rc<av_iface::EngineString>> {
    let addr = m.get_data(n);
    if addr == 0 {
        return None;
    }
    let v = MESSAGE_STRINGS.with(|l| void_lookup(l, addr));
    Some(v.unwrap_or_else(|| panic!("void{n} 0x{addr:x} is no registered cIGZString")))
}

fn void_register<T: ?Sized>(list: &RefCell<Vec<(u64, Weak<T>)>>, obj: &Rc<T>) -> u64 {
    let addr = Rc::as_ptr(obj).cast::<()>() as u64;
    let mut l = list.borrow_mut();
    l.retain(|(a, w)| *a != addr && w.strong_count() > 0);
    l.push((addr, Rc::downgrade(obj)));
    addr
}

fn void_lookup<T: ?Sized>(list: &RefCell<Vec<(u64, Weak<T>)>>, addr: u64) -> Option<Rc<T>> {
    list.borrow().iter().find(|(a, _)| *a == addr).and_then(|(_, w)| w.upgrade())
}

/// Registers a segment that goes in a message void (SetVoidN): returns the address to
/// store with `SetData`.
pub fn register_message_segment(seg: &Rc<dyn PersistDBSegment>) -> u64 {
    MESSAGE_SEGMENTS.with(|l| void_register(l, seg))
}

/// Registers a VariantInterface that goes in a message void: returns the address.
pub fn register_message_variant(v: &Rc<dyn VariantInterface>) -> u64 {
    MESSAGE_VARIANTS.with(|l| void_register(l, v))
}

/// Reads void `n` of a load/save message as a segment: null is None.
/// A non-null address nobody registered would be a wild pointer.
pub fn message_segment(m: &dyn Message2, n: usize) -> Option<Rc<dyn PersistDBSegment>> {
    let addr = m.get_data(n);
    if addr == 0 {
        return None;
    }
    let seg = MESSAGE_SEGMENTS.with(|l| void_lookup(l, addr));
    Some(seg.unwrap_or_else(|| panic!("void{n} 0x{addr:x} is no registered cIGZPersistDBSegment")))
}

/// Reads void `n` of a load message as a variant: null is None.
pub fn message_variant(m: &dyn Message2, n: usize) -> Option<Rc<dyn VariantInterface>> {
    let addr = m.get_data(n);
    if addr == 0 {
        return None;
    }
    let v = MESSAGE_VARIANTS.with(|l| void_lookup(l, addr));
    Some(v.unwrap_or_else(|| panic!("void{n} 0x{addr:x} is no registered cIGZVariant")))
}

#[cfg(test)]
mod message_void_tests {
    use super::*;
    use framework::message2::StandardMessage;

    /// An opaque segment: the test only checks object identity through the message voids.
    struct Seg;
    impl framework::Object for Seg {}
    impl persist::iface::FakePersistDBSegment for Seg {}

    /// Checks that the `LoadCity` read message (`load_save_message` in app/mod.rs: void1 = segment, void3 = variant) reads back: void 1 and void 3 give back the same objects, null gives None, and a dropped object is not resurrected.
    #[test]
    fn load_message_voids_round_trip() {
        let seg: Rc<dyn PersistDBSegment> = Rc::new(Seg);
        let var: Rc<dyn VariantInterface> = ::av_lib::property::VariantCom::new().into_rc();
        let m = StandardMessage::with_type(0);
        m.set_data(1, register_message_segment(&seg));
        m.set_data(3, register_message_variant(&var));
        let s2 = message_segment(&*m, 1).expect("void1");
        assert!(Rc::ptr_eq(&s2, &seg));
        let variant_obj = message_variant(&*m, 3).expect("void3");
        assert!(Rc::ptr_eq(&variant_obj, &var));
        assert!(message_segment(&*m, 2).is_none());
        assert!(message_variant(&*m, 2).is_none());
        drop((s2, variant_obj));
        let addr = m.get_data(1);
        drop(seg);
        assert!(MESSAGE_SEGMENTS.with(|l| void_lookup(l, addr)).is_none());
    }
}
