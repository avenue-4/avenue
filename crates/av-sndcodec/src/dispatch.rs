//! Function pointers stored in library memory keep the ORIGINAL function address (so the bytes
//! of a struct equal the original's); this maps such an address to the Rust port of the function.
//!
//! One typed [`Table`] per C signature (no `dyn Any`): the owning task registers its functions in
//! the table of their signature (`TABLE.register(0x1008..., f)`), the caller looks the address up
//! (`TABLE.get(addr)`). An unregistered address panics with the address: that can only happen
//! before the task that owns the function lands.

use std::collections::BTreeMap;
use std::sync::RwLock;

use crate::Snd;
use crate::mem::{Mem, SndPtr};

/// Address -> fn of one signature.
pub struct Table<F: Copy> {
    name: &'static str,
    map: RwLock<BTreeMap<u64, F>>,
}

impl<F: Copy> Table<F> {
    pub const fn new(name: &'static str) -> Self {
        Table { name, map: RwLock::new(BTreeMap::new()) }
    }

    /// Registers `f` as the port of the original function at `addr` (idempotent for one fn).
    pub fn register(&self, addr: u64, f: F) {
        self.map.write().unwrap().insert(addr, f);
    }

    /// The port of the function at `addr`, if registered.
    pub fn find(&self, addr: u64) -> Option<F> {
        self.map.read().unwrap().get(&addr).copied()
    }

    /// The port of the function at `addr`; panics with the address when none is registered.
    pub fn get(&self, addr: u64) -> F {
        self.find(addr)
            .unwrap_or_else(|| panic!("av-sndcodec dispatch {}: no function registered at {addr:#x}", self.name))
    }
}

/// Frames-done callback for a packet player, called when its pending callback data is flushed. Takes `(int player, int frames, long user)`.
pub type PktFramesFn = fn(&mut Snd, i32, i32, u64) -> u64;
pub static PKT_FRAMES: Table<PktFramesFn> = Table::new("SNDPKTPLAY frames callback");

/// The "buffer done" callback for a packet player: `(void* buffer, long user)`.
pub type PktBufferFn = fn(&mut Snd, u64, u64) -> u64;
pub static PKT_BUFFER: Table<PktBufferFn> = Table::new("SNDPKTPLAY buffer callback");

/// A client run at 100 Hz. Takes no arguments and is kept in the 100 Hz client table.
pub type ClientFn = fn(&mut Snd);
pub static CLIENT_100HZ: Table<ClientFn> = Table::new("100 Hz client");

/// Restore hooks run during sound-system restore. Each takes no arguments and its return value is ignored. The AEMS subsystem registers its restore hook here.
pub static RESTORE_HOOK: Table<ClientFn> = Table::new("SNDSYS restore hook");

/// A software filter node's run function:
/// `unsigned f(void* node, unsigned frames, void* a, void* b, int port)`. A node pulls its input
/// from the upstream node it is linked to through this pointer; see [`crate::mix`].
pub type FilterFn = fn(&mut Snd, u64, u32, u64, u64, i32) -> u32;
pub static FILTER: Table<FilterFn> = Table::new("SFILTER run");

/// A software filter node's restore function: `void f(void* node)`, frees what the node
/// allocated. The unpack filters (S03) are the first node of a voice's chain and ignore `a`.
pub type FilterRestoreFn = fn(&mut Snd, u64);
pub static FILTER_RESTORE: Table<FilterRestoreFn> = Table::new("SFILTER restore");

/// Init function for an unpack filter, stored per slot. Takes a node pointer and the unpack init parameters.
pub type UnpackInitFn = fn(&mut Snd, SndPtr, SndPtr);
pub static UNPACK_INIT: Table<UnpackInitFn> = Table::new("unpack init");

/// The "frames played" query an unpack init stores in the unpack init parameters (returned to
/// the caller of the unpack-all-init step): `int f(void* node)`.
pub type GetFrameFn = fn(&Mem, SndPtr) -> i32;
pub static GETFRAME: Table<GetFrameFn> = Table::new("unpack getframe");

/// A sample-format decoder: `void f(int n, void* src, float* dst)` (the unpackers pass a fourth
/// argument the decoder ignores).
pub type DecodeFn = fn(&mut Mem, i32, SndPtr, SndPtr);
pub static DECODE: Table<DecodeFn> = Table::new("sample decoder");

/// The block decoder of a `SND::CEAXABLKDecf` (object+0, `SND::decodexac`): `void
/// f(MXAPACKETF*)`.
pub type XaPacketFn = fn(&mut Mem, SndPtr);
pub static XA_PACKET: Table<XaPacketFn> = Table::new("CEAXABLKDecf packet decoder");

/// Allocator for CODA data: takes a size and returns a new pointer. Installed through the CODA new-setter.
pub type CodaNewFn = fn(&mut Snd, u64) -> SndPtr;
pub static CODA_NEW: Table<CodaNewFn> = Table::new("CODANew");

/// Deallocator for CODA data, installed through the CODA delete-setter.
pub type CodaDeleteFn = fn(&mut Snd, SndPtr);
pub static CODA_DELETE: Table<CodaDeleteFn> = Table::new("CODADelete");

/// Called when a mixer voice ends, with the voice index. Set when the mixer is created and invoked when the mixer stops a voice.
pub type VoiceFn = fn(&mut Snd, i32);
pub static MIX_VOICE_END: Table<VoiceFn> = Table::new("mixer voice end");

/// The mixer's accumulate function, set by the mixer reset: `void f(int n, float* src, float*
/// dst, float gain)`.
pub type MixFn = fn(&mut Mem, i32, SndPtr, SndPtr, f32);
pub static MIX_ADD: Table<MixFn> = Table::new("mixer accumulate");

/// The fx init hook: `void f(MIXFXHEADER*)`.
pub type FxInitFn = fn(&mut Snd, SndPtr);
pub static FX_INIT: Table<FxInitFn> = Table::new("fx init");

/// Fx-add hook called once per mixer audio slice with `n`.
pub type FxAddFn = fn(&mut Snd, i32);
pub static FX_ADD: Table<FxAddFn> = Table::new("fx add");

/// Per-voice driver stop function, called with the voice node. Stored when playback starts; the dynamic reverb filter registers its stop function here.
pub type DrvNodeFn = fn(&mut Snd, SndPtr);
pub static DRV_STOP: Table<DrvNodeFn> = Table::new("driver voice stop");

/// Per-voice "is it over" query, called with the voice node. Returns an int.
pub type DrvOverFn = fn(&mut Snd, SndPtr) -> i32;
pub static DRV_OVER: Table<DrvOverFn> = Table::new("driver voice over");

/// Per-voice driver setter taking the voice node and one int. Used for pitch, time multiplier, fx level, low pass, high pass and latency, each in its own slot. Stored when playback starts.
pub type DrvSetIntFn = fn(&mut Snd, SndPtr, i32);
pub static DRV_SET_INT: Table<DrvSetIntFn> = Table::new("driver voice int setter");

/// Per-voice 3D position setter taking the voice node, an azimuth and an elevation. Called by the platform's 3D position update and when playback starts.
pub type DrvSet3dFn = fn(&mut Snd, SndPtr, i32, i32);
pub static DRV_SET3DPOS: Table<DrvSet3dFn> = Table::new("driver voice set 3d position");

/// Per-voice frame queries: one returns the frame currently played, the other the number of frames that can be buffered. Kept apart from [`GETFRAME`] because the `DirectSound` versions need the whole instance to read the playback cursor.
pub static DRV_GETFRAME: Table<DrvOverFn> = Table::new("driver voice frame query");

/// Driver fx hook taking an int. Stored by the platform's fx init.
pub static DRV_SETFX: Table<VoiceFn> = Table::new("driver fx hook");

/// A driver voice init (`SFILTER_dynrvinit`): `int f(void* node, void* params)`.
pub type DrvInitFn = fn(&mut Snd, SndPtr, SndPtr) -> i32;
pub static DRV_INIT: Table<DrvInitFn> = Table::new("driver voice init");

/// Resampler core, one of several implementations selected at filter init. Called per block with the count, source and destination buffers, the index and fraction cursors, and the pitch split into high and low 16 bits.
pub type RsfCoreFn = fn(&mut Mem, i32, SndPtr, SndPtr, SndPtr, SndPtr, i32, i32);
pub static RSF_CORE: Table<RsfCoreFn> = Table::new("resampler core");

/// Timer thread hook, called with no arguments.
pub static TIMER_HOOK: Table<ClientFn> = Table::new("driver timer hook");

/// `IKsPropertySet::Set` (slot 4) of an object with the given vptr: `(this, guid, id, inst,
/// ninst, data, len)`. The Mac shim has no `IKsPropertySet`; only test doubles register here.
pub type KsSetFn = fn(&mut Snd, SndPtr, SndPtr, u32, SndPtr, u32, SndPtr, u32) -> i32;
pub static KS_SET: Table<KsSetFn> = Table::new("IKsPropertySet::Set");

/// `IKsPropertySet::QuerySupport` (slot 5): `(this, guid, id, out)`.
pub type KsQuerySupportFn = fn(&mut Snd, SndPtr, SndPtr, u32, SndPtr) -> i32;
pub static KS_QUERY_SUPPORT: Table<KsQuerySupportFn> = Table::new("IKsPropertySet::QuerySupport");

/// User-data callbacks for banks, called with a block holding the event, data and length.
pub static BANK_USERDATA: Table<DrvNodeFn> = Table::new("bank user-data callback");

/// Bank remove callback taking an int and returning an int. Stored when a bank is added.
pub type BankRemoveFn = fn(&mut Snd, i32) -> i32;
pub static BANK_REMOVE: Table<BankRemoveFn> = Table::new("bank remove");

/// AEMS component evaluator, one per component type, called with the component and its module. Only the destroy path reads the module.
pub type AemsCompFn = fn(&mut Snd, SndPtr, SndPtr);
pub static AEMS_COMP: Table<AemsCompFn> = Table::new("AEMS component update");

/// AEMS player hook, called with the player component. Registered when the bank is linked and called when the player is updated or an instance is destroyed.
pub static AEMS_PLAYER: Table<DrvNodeFn> = Table::new("AEMS player hook");

/// AEMS entry points taking one pointer and returning an int: begin-event, called with an event, and add-system, called with an event layer.
pub type AemsEventFn = fn(&mut Snd, SndPtr) -> i32;
pub static AEMS_EVENT: Table<AemsEventFn> = Table::new("SNDAEMS event entry");

/// AEMS remove-system entry point. Takes no arguments, returns an int, and is called from the restore path.
pub type AemsVoidFn = fn(&mut Snd) -> i32;
pub static AEMS_VOID: Table<AemsVoidFn> = Table::new("SNDAEMS int(void) entry");

/// AEMS remove-module-bank entry point. Takes an int, returns an int, and is called when a system is removed.
pub type AemsIntFn = fn(&mut Snd, i32) -> i32;
pub static AEMS_INT: Table<AemsIntFn> = Table::new("SNDAEMS int(int) entry");

/// AEMS end-event entry point. Takes an int and an event pointer, returns an int.
pub type AemsIntPtrFn = fn(&mut Snd, i32, SndPtr) -> i32;
pub static AEMS_INT_PTR: Table<AemsIntPtrFn> = Table::new("SNDAEMS int(int, void*) entry");

/// AEMS set-global entry point. Takes two ints, returns an int.
pub type AemsIntIntFn = fn(&mut Snd, i32, i32) -> i32;
pub static AEMS_INT_INT: Table<AemsIntIntFn> = Table::new("SNDAEMS int(int, int) entry");

/// AEMS add-module-bank entry point. Takes a bank pointer, a name, an int and a bank allocator, which is a [`AEMS_BANKMALLOC`] function. Returns an int.
pub type AemsAddBankFn = fn(&mut Snd, SndPtr, SndPtr, i32, u64) -> i32;
pub static AEMS_ADDBANK: Table<AemsAddBankFn> = Table::new("SNDAEMS addmodulebank entry");

/// Allocator supplied by the caller for module banks, called with the bank, the size needed and the size of the data; returns a pointer. The game's module-bank allocator returns its first argument, so the bank is resolved in place.
pub type AemsBankMallocFn = fn(&mut Snd, SndPtr, i32, i32) -> SndPtr;
pub static AEMS_BANKMALLOC: Table<AemsBankMallocFn> = Table::new("AEMS module bank malloc");

/// Send callback, one per registered slot, called with the instance id and the event. Only the first registered entries are valid.
pub type AemsSendFn = fn(&mut Snd, i32, SndPtr);
pub static AEMS_SEND: Table<AemsSendFn> = Table::new("AEMS send callback");

#[cfg(test)]
mod tests {
    use super::*;

    fn a(_: &mut Snd, x: u64, y: u64) -> u64 {
        x + y
    }
    fn b(_: &mut Snd, x: u64, y: u64) -> u64 {
        x * y
    }

    #[test]
    fn register_find_get() {
        static T: Table<PktBufferFn> = Table::new("test");
        assert!(T.find(0x1000).is_none());
        T.register(0x1000, a);
        T.register(0x2000, b);
        let mut s = Snd::new();
        assert_eq!(T.get(0x1000)(&mut s, 3, 4), 7);
        assert_eq!(T.get(0x2000)(&mut s, 3, 4), 12);
        T.register(0x1000, b);
        assert_eq!(T.get(0x1000)(&mut s, 3, 4), 12);
        let e = std::panic::catch_unwind(|| T.get(0x3000)).err().unwrap();
        assert!(e.downcast_ref::<String>().unwrap().contains("0x3000"));
    }
}
