//! Virtual calls inside the shim: the original calls through the vptr stored in the object
//! (`(*obj)->slot(obj, ..)`); the port reads the same vptr from [`crate::Mem`] and dispatches to
//! the Rust method of the class whose vtable it is. A vptr of no shim class panics with its
//! value (the original would jump through a foreign or freed vtable).

use crate::Snd;
use crate::mem::SndPtr;

use super::dsound_3d_mac::{IDirectSound3DBufferMac, IDirectSound3DListenerMac, VT_3DBUF, VT_LISTENER};
use super::dsound_mac::{
    IDirectSoundBufferMac, IDirectSoundMac, VT_BUF_MAC, VT_BUF_MAC_UNK, VT_DS_MAC, VT_DS_MAC_UNK, buf, ds,
};

fn bad(what: &str, this: SndPtr, vptr: SndPtr) -> ! {
    panic!("av-sndcodec shim: {what} on {this:#x} through vptr {vptr:#x}, which is no shim class")
}

/// Adds a reference to the object.
pub fn add_ref(s: &mut Snd, this: SndPtr) -> i64 {
    match s.r64(this) {
        VT_DS_MAC => i64::from(IDirectSoundMac::add_ref(s, this)),
        VT_BUF_MAC => i64::from(IDirectSoundBufferMac::add_ref(s, this)),
        VT_3DBUF => IDirectSound3DBufferMac::add_ref(s, this).cast_signed(),
        VT_LISTENER => i64::from(IDirectSound3DListenerMac::add_ref(s, this)),
        v => bad("AddRef", this, v),
    }
}

/// Releases a reference to the object.
pub fn release(s: &mut Snd, this: SndPtr) -> i64 {
    match s.r64(this) {
        VT_DS_MAC => i64::from(IDirectSoundMac::release(s, this)),
        VT_BUF_MAC => i64::from(IDirectSoundBufferMac::release(s, this)),
        VT_3DBUF => IDirectSound3DBufferMac::release(s, this).cast_signed(),
        VT_LISTENER => i64::from(IDirectSound3DListenerMac::release(s, this)),
        v => bad("Release", this, v),
    }
}

/// Stops the buffer.
pub fn stop(s: &mut Snd, this: SndPtr) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::stop(s, this),
        v => bad("IDirectSoundBuffer::Stop", this, v),
    }
}

/// Deleting destructor thunk for the `IUnknown_Mac` subobject, run when its release count
/// reaches zero.
pub fn unknown_mac_deleting_dtor(s: &mut Snd, sub: SndPtr) {
    match s.r64(sub) {
        // Non-virtual thunk for the deleting destructor of the DirectSound object.
        VT_DS_MAC_UNK => IDirectSoundMac::dtor_deleting(s, sub - ds::UNK),
        // Non-virtual thunk for the deleting destructor of the DirectSound buffer object.
        VT_BUF_MAC_UNK => IDirectSoundBufferMac::dtor_deleting(s, sub - buf::UNK),
        v => bad("IUnknown_Mac deleting destructor", sub, v),
    }
}

/// `__dynamic_cast(p, &typeinfo(IDirectSoundBuffer), &typeinfo(IDirectSoundBuffer_Mac), 0)`:
/// `p` when its dynamic type is `IDirectSoundBuffer_Mac` (the base is at offset 0), else null.
pub fn dynamic_cast_buffer(s: &mut Snd, p: SndPtr) -> SndPtr {
    if p != 0 && s.r64(p) == VT_BUF_MAC { p } else { 0 }
}

// ---- the slots the DirectSound driver (`win/sdirectx.rs`, S06) calls through the vtables ----

/// Queries the object for an interface: `(iid, out)`.
pub fn query_interface(s: &mut Snd, this: SndPtr, iid: SndPtr, out: SndPtr) -> i32 {
    match s.r64(this) {
        VT_DS_MAC => IDirectSoundMac::query_interface(s, this, iid, out),
        VT_BUF_MAC => IDirectSoundBufferMac::query_interface(s, this, iid, out),
        VT_3DBUF => IDirectSound3DBufferMac::query_interface(s, this, iid, out),
        VT_LISTENER => IDirectSound3DListenerMac::query_interface(s, this, iid, out),
        v => bad("IUnknown::query_interface", this, v),
    }
}

/// Creates a sound buffer from `(desc, out, outer)`.
pub fn create_sound_buffer(s: &mut Snd, this: SndPtr, desc: SndPtr, out: SndPtr, outer: SndPtr) -> i32 {
    match s.r64(this) {
        VT_DS_MAC => IDirectSoundMac::create_sound_buffer(s, this, desc, out, outer),
        v => bad("IDirectSound::CreateSoundBuffer", this, v),
    }
}

/// Gets the device capabilities into `caps`.
pub fn get_caps(s: &mut Snd, this: SndPtr, caps: SndPtr) -> i32 {
    match s.r64(this) {
        VT_DS_MAC => IDirectSoundMac::get_caps(s, this, caps),
        v => bad("IDirectSound::GetCaps", this, v),
    }
}

/// Gets the current play and write positions into `play` and `write`.
pub fn get_current_position(s: &mut Snd, this: SndPtr, play: SndPtr, write: SndPtr) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::get_current_position(s, this, play, write),
        v => bad("IDirectSoundBuffer::GetCurrentPosition", this, v),
    }
}

/// Gets the buffer status into `out`.
pub fn get_status(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::get_status(s, this, out),
        v => bad("IDirectSoundBuffer::GetStatus", this, v),
    }
}

/// Locks part of the buffer: `(off, bytes, p1, n1, p2, n2, flags)`.
#[allow(clippy::too_many_arguments)]
pub fn lock(
    s: &mut Snd,
    this: SndPtr,
    off: u32,
    bytes: u32,
    p1: SndPtr,
    n1: SndPtr,
    p2: SndPtr,
    n2: SndPtr,
    flags: u32,
) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::lock(s, this, off, bytes, p1, n1, p2, n2, flags),
        v => bad("IDirectSoundBuffer::Lock", this, v),
    }
}

/// Plays the buffer: `(r1, prio, flags)`.
pub fn play(s: &mut Snd, this: SndPtr, r1: u32, prio: u32, flags: u32) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::play(s, this, r1, prio, flags),
        v => bad("IDirectSoundBuffer::Play", this, v),
    }
}

/// Sets the current play position to `pos`.
pub fn set_current_position(s: &mut Snd, this: SndPtr, pos: u32) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::set_current_position(s, this, pos),
        v => bad("IDirectSoundBuffer::SetCurrentPosition", this, v),
    }
}

/// Sets the buffer format from `wfx`.
pub fn set_format(s: &mut Snd, this: SndPtr, wfx: SndPtr) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::set_format(s, this, wfx),
        v => bad("IDirectSoundBuffer::SetFormat", this, v),
    }
}

/// Duplicates the buffer `src` into `out`.
pub fn duplicate_sound_buffer(s: &mut Snd, this: SndPtr, src: SndPtr, out: SndPtr) -> i32 {
    match s.r64(this) {
        VT_DS_MAC => IDirectSoundMac::duplicate_sound_buffer(s, this, src, out),
        v => bad("IDirectSound::DuplicateSoundBuffer", this, v),
    }
}

/// Sets the volume to `vol`.
pub fn set_volume(s: &mut Snd, this: SndPtr, vol: i32) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::set_volume(s, this, vol),
        v => bad("IDirectSoundBuffer::SetVolume", this, v),
    }
}

/// Sets the frequency to `hz`.
pub fn set_frequency(s: &mut Snd, this: SndPtr, hz: u32) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::set_frequency(s, this, hz),
        v => bad("IDirectSoundBuffer::SetFrequency", this, v),
    }
}

/// Unlocks the buffer regions `(p1, n1, p2, n2)`.
pub fn unlock(s: &mut Snd, this: SndPtr, p1: SndPtr, n1: u32, p2: SndPtr, n2: u32) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::unlock(s, this, p1, n1, p2, n2),
        v => bad("IDirectSoundBuffer::Unlock", this, v),
    }
}

/// Restores the buffer after it was lost.
pub fn restore(s: &mut Snd, this: SndPtr) -> i32 {
    match s.r64(this) {
        VT_BUF_MAC => IDirectSoundBufferMac::restore(s, this),
        v => bad("IDirectSoundBuffer::Restore", this, v),
    }
}

/// Sets the 3D position to `x`, `y`, `z`, with `apply`.
pub fn set_position_3d(s: &mut Snd, this: SndPtr, x: f32, y: f32, z: f32, apply: u32) -> i32 {
    match s.r64(this) {
        VT_3DBUF => IDirectSound3DBufferMac::set_position(s, this, x, y, z, apply),
        v => bad("IDirectSound3DBuffer::SetPosition", this, v),
    }
}

/// Sets a property: `Set(guid, id, inst, ninst, data, len)`. The Mac shim has no property set
/// interface (every interface query for it fails), so only an object registered in
/// [`crate::dispatch::KS_SET`] by its vptr (a test double) can be reached; anything else would make
/// the call jump through a foreign vtable.
#[allow(clippy::too_many_arguments)]
pub fn ks_set(
    s: &mut Snd,
    this: SndPtr,
    guid: SndPtr,
    id: u32,
    inst: SndPtr,
    ninst: u32,
    property_data: SndPtr,
    len: u32,
) -> i32 {
    let v = s.r64(this);
    match crate::dispatch::KS_SET.find(v) {
        Some(f) => f(s, this, guid, id, inst, ninst, property_data, len),
        None => bad("IKsPropertySet::Set", this, v),
    }
}

/// Queries whether a property is supported, given `guid`, `id` and `out`; see [`ks_set`].
pub fn ks_query_support(s: &mut Snd, this: SndPtr, guid: SndPtr, id: u32, out: SndPtr) -> i32 {
    let v = s.r64(this);
    match crate::dispatch::KS_QUERY_SUPPORT.find(v) {
        Some(f) => f(s, this, guid, id, out),
        None => bad("IKsPropertySet::QuerySupport", this, v),
    }
}
