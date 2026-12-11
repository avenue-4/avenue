//! The Mac side of SND: the `DirectSound` shim and what it reaches outside `SND`.
//! COM objects in the shim live in [`crate::Mem`] with the layout the driver expects: the vptr holds the vtable address, fields sit at fixed offsets, and objects are allocated by [`crate::Mem::alloc`]
//! because the `DirectSound` driver keeps their pointers in its own structs and writes through the pointers `Lock` returns.
//! The vtable slots are the inherent methods of [`dsound_mac::IDirectSoundMac`], [`dsound_mac::IDirectSoundBufferMac`], [`dsound_3d_mac::IDirectSound3DBufferMac`] and [`dsound_3d_mac::IDirectSound3DListenerMac`] (`fn(&mut Snd, this, ..)`); a virtual call inside the shim goes through [`vcall`], which dispatches on the vptr stored in the object.
//! The one agreed divergence: each buffer's `CoreAudio` `AudioQueue` is [`audio_queue`], a callback voice of the cpal mixer (`sound::backend::mixer`).

pub mod audio_queue;
pub mod dsound_3d_mac;
pub mod dsound_mac;
pub mod enum_list_swap;
pub mod iunknown_mac;
pub mod mtxlib;
pub mod vcall;

use crate::mem::{IMAGE_BASE, Mem, SndPtr};

/// Global ambient volume limit, initialised to 1.0f.
pub const AMBIENT_VOLUME_LIMIT: SndPtr = IMAGE_BASE + 0xb0_b5d4;
/// Interface ID for `IDirectSound3DBuffer`.
/// The GUID is 24 bytes: `unsigned long Data1`, then `Data2`, `Data3`, and `Data4[8]`.
pub const IID_IDIRECTSOUND3DBUFFER: SndPtr = IMAGE_BASE + 0xa3_4d30;
/// Interface ID for `IDirectSound3DListener`.
pub const IID_IDIRECTSOUND3DLISTENER: SndPtr = IMAGE_BASE + 0xa3_4d60;
/// Interface ID for `IDirectSoundBuffer8`.
pub const IID_IDIRECTSOUNDBUFFER8: SndPtr = IMAGE_BASE + 0xa3_4d78;

/// The bytes of the three IIDs at the addresses above, as the binary has them (read from the
/// image; `tests/dsound_orig.rs` checks them against the original process).
pub const IID_BYTES: [(SndPtr, [u8; 24]); 3] = [
    (
        IID_IDIRECTSOUND3DBUFFER,
        [
            0x86, 0xfa, 0x9a, 0x27, 0, 0, 0, 0, 0x81, 0x49, 0xce, 0x11, 0xa5, 0x21, 0x00, 0x20, 0xaf, 0x0b, 0xe5, 0x60,
            0, 0, 0, 0,
        ],
    ),
    (
        IID_IDIRECTSOUND3DLISTENER,
        [
            0x84, 0xfa, 0x9a, 0x27, 0, 0, 0, 0, 0x81, 0x49, 0xce, 0x11, 0xa5, 0x21, 0x00, 0x20, 0xaf, 0x0b, 0xe5, 0x60,
            0, 0, 0, 0,
        ],
    ),
    (
        IID_IDIRECTSOUNDBUFFER8,
        [
            0x49, 0xa4, 0x25, 0x68, 0, 0, 0, 0, 0x24, 0x75, 0x82, 0x4d, 0x92, 0x0f, 0x50, 0xe3, 0x6a, 0xb3, 0xab, 0x1e,
            0, 0, 0, 0,
        ],
    ),
];

/// Maps the shim's initialized data outside `__common`/`__bss` at its original addresses: the
/// IIDs callers pass by address and `_gAmbientVolumeLimit`. Called by `globals::map_globals`.
pub fn map_shim_globals(m: &mut Mem) {
    for (a, b) in IID_BYTES {
        m.map_bytes(a, b.to_vec(), "__const:IID");
    }
    m.map_bytes(AMBIENT_VOLUME_LIMIT, 1f32.to_bits().to_le_bytes().to_vec(), "__data:gAmbientVolumeLimit");
}
