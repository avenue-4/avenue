//! `IUnknown_Mac` (`Mac/ASL/IUnknown_Mac.cp`): the reference count every Mac `DirectSound` object
//! embeds as a subobject (at +8 in `IDirectSound_Mac` and `IDirectSoundBuffer_Mac`).
//! Layout: vptr at +0, `u32` count at +8.

use crate::Snd;
use crate::mem::{IMAGE_BASE, SndPtr};

/// Vtable pointer for `IUnknown_Mac` objects, referring to the vtable's entry at offset 0x10.
pub const VT_IUNKNOWN_MAC: SndPtr = IMAGE_BASE + 0xaf_07a0;
/// The reference count's offset in the subobject.
pub const COUNT: u64 = 0x8;

pub struct IUnknownMac;

impl IUnknownMac {
    /// Constructor: installs the `IUnknown_Mac` vtable and sets the reference count to zero.
    pub fn ctor(s: &mut Snd, this: SndPtr) {
        s.w64(this, VT_IUNKNOWN_MAC);
        s.w32(this + COUNT, 0);
    }

    /// Destructors are all empty: the class is abstract and its destructor variants are never reached through the vtable.
    pub fn dtor(_s: &mut Snd, _this: SndPtr) {}

    /// Increments the reference count.
    pub fn add_ref(s: &mut Snd, this: SndPtr) -> i32 {
        let n = s.r32(this + COUNT).wrapping_add(1);
        s.w32(this + COUNT, n);
        n.cast_signed()
    }

    /// Decrements the reference count. When it reaches zero, the object is deleted through its virtual deleting destructor (vtable slot 4).
    pub fn release(s: &mut Snd, this: SndPtr) -> i32 {
        let n = s.r32(this + COUNT).wrapping_sub(1);
        s.w32(this + COUNT, n);
        if n != 0 {
            return n.cast_signed();
        }
        super::vcall::unknown_mac_deleting_dtor(s, this);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctor_add_ref_release_count() {
        let mut s = Snd::new();
        let o = s.alloc(0x10, "IUnknown_Mac");
        s.w64(o + 8, 0xdead_0000_beef);
        IUnknownMac::ctor(&mut s, o);
        assert_eq!((s.r64(o), s.r32(o + 8)), (VT_IUNKNOWN_MAC, 0));
        assert_eq!(s.r32(o + 12), 0xdead, "ctor writes only the 4-byte count");
        assert_eq!(IUnknownMac::add_ref(&mut s, o), 1);
        assert_eq!(IUnknownMac::add_ref(&mut s, o), 2);
        assert_eq!(IUnknownMac::release(&mut s, o), 1);
        IUnknownMac::dtor(&mut s, o);
        assert_eq!(s.r32(o + 8), 1);
    }

    #[test]
    fn release_to_zero_calls_the_deleting_dtor_of_the_vptr() {
        let mut s = Snd::new();
        let o = s.alloc(0x10, "IUnknown_Mac");
        IUnknownMac::ctor(&mut s, o);
        s.w32(o + 8, 1);
        // IUnknown_Mac's own slot 4 is never reached in the original (abstract class): the port
        // panics with the vptr, the equivalent of calling a pure virtual.
        let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| IUnknownMac::release(&mut s, o))).unwrap_err();
        assert!(crate::panic_text(&*e).contains(&format!("{VT_IUNKNOWN_MAC:#x}")));
    }
}
