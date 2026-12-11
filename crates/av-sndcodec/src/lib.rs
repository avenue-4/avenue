//! SND, the C sound library the game links (its common, mixer, Windows, codec and Mac parts) and
//! the Mac `DirectSound` shim, ported 1:1. `av_audio`'s `EaSnd` trait gets its implementation from
//! here (S12).
//!
//! Decisions (recorded by S01; later tasks follow them):
//! - **A crate of its own**, not a module of `crates/sound`: `SND` is a separate C library
//!   with its own global state, driver and heap, while `sound` is the engine's sound module plus the
//!   `AVAudioPlayer` backend with a 1:1 source mapping. A separate crate also builds alone in a
//!   task worktree and lets `av_audio` depend on it without pulling the library into `sound`.
//!   Layout mirrors the original: `cmn/<file>.rs`, `mix/`, `win/`, `coda/`, `mac/`; module names =
//!   file names.
//! - **Memory** ([`mem`]): the C code runs over one flat little-endian address space ([`Mem`],
//!   pointers are [`SndPtr`] = u64, `x86_64` sizes and alignment). The globals sit at their
//!   ORIGINAL addresses ([`globals`]; whole `__common`/`__bss` sections, the initialized tables
//!   from [`tables`], generated from the binary); heap and malloc blocks at synthetic addresses
//!   from [`mem::HEAP_BASE`], 16-aligned like the Mac malloc. Struct fields are read through
//!   accessors at the binary's offsets. Oracle comparisons relocate pointers by each side's region
//!   base.
//! - **Function pointers** stored in memory keep the original address; [`dispatch`] maps an address
//!   to the Rust fn through one typed table per C signature.
//! - **State** ([`Snd`]): the address space plus the few things that are not bytes in it (the
//!   `_sVARegionMap` tree). Every library function takes `&mut Snd` (or `&Mem` / `&mut Mem` when it
//!   touches only memory).
//! - **Concurrency** ([`state`]): one recursive lock ([`state::SNDLOCK`], the pthread mutex of
//!   `SNDI_mutexalloc`, `PTHREAD_MUTEX_RECURSIVE`) guards the instance. `SNDSYS_entercritical`
//!   takes it as the original; [`state::SND`]`.with(..)` is how the game thread, the driver timer
//!   thread (S06) and the output callback (S05) reach the process-wide instance (it holds the same
//!   lock, so nested critical sections only deepen it).
//! - **Floats**: SSE `float` semantics; [`sse`] applies the x86 NaN rules where a NaN can come out
//!   (the host's default NaN differs). No `mul_add`, no reassociation.
//! - **Filter graph** ([`mix`]): SFILTER nodes live in [`Mem`] with the original layout; their
//!   run/restore pointers keep the original addresses and go through [`dispatch::FILTER`] /
//!   [`dispatch::FILTER_RESTORE`] ([`mix::register`] fills them; [`Snd::new`] calls it).
//! - **Registration**: [`Snd::new`] registers every ported function the library reaches through a
//!   stored pointer (`mix::register`, `coda::register`), so any instance can dispatch them; the
//!   mixer's hooks (the mixer voice-end hook, the fx init and add hooks, the accumulate hook, the
//!   coda allocators `SNDI_New`/`SNDI_Delete`) included; `cmn::register` adds `_SNDbankremove` (the
//!   bank-remove slot of the `sndgs` struct, [`dispatch::BANK_REMOVE`]).
//! - **AEMS runtime** (S09, `cmn::saems`): `_aemscompinfo` and the SNDAEMS pointer table are mapped
//!   from the binary's bytes (`tables::AEMS_DATA`); the component evaluators go through
//!   [`dispatch::AEMS_COMP`], the `_sndaems` player hooks through [`dispatch::AEMS_PLAYER`]
//!   (`cmn::register` adds `SNDAEMSI_updateplayerbank`), `_AEMSI_timerupdate` is a
//!   [`dispatch::CLIENT_100HZ`] client; `_SNDAEMSI_beginevent` (S10) is reached through
//!   [`dispatch::AEMS_EVENT`].
//! - **AEMS system API** (S10, `cmn::saems` part 2, `cmn::saemsamb`, `mac::enum_list_swap`): the
//!   SNDAEMS pointer table's entry points (`cmn::saems::sndaems_*`) read their slot and call
//!   through the typed tables ([`dispatch::AEMS_EVENT`], `AEMS_VOID`, `AEMS_INT`, ...). The module
//!   banks are resolved IN PLACE (the game's `modulebankmalloc` returns its argument): the caller's
//!   bytes become an external `Mem` region (`sndaems_addmodulebank_bytes`,
//!   `sndaems_addsystem_bytes`) released by `_SNDAEMSI_removemodulebank` / `_removesystem`. The
//!   three `EnumListSwap` `std::map<T*, bool>` statics are [`Snd`] fields.
//! - **Mac `DirectSound` shim** ([`mac`], S05): COM objects in `Mem` at the binary's layout; the
//!   `AudioQueue` of each buffer is a callback voice of `sound`'s cpal mixer.
//! - **Forward stubs**: none left (S06 replaced `_SNDstop`, S11 `SNDSYSI_100hzserver` and
//!   `SNDREAL_exithandler`).
//! - **`DirectSound` driver** ([`win`], S06): `win::sdirectx` over the shim through [`mac::vcall`];
//!   the timer is a `std::thread` over [`state::SND`], or none with [`Snd::drv_offline`] (the
//!   caller drives `SNDDRV_directserver`).

pub mod cmn;
pub mod coda;
pub mod dispatch;
pub mod globals;
pub mod mac;
pub mod mem;
pub mod mix;
pub mod sse;
pub mod state;
pub mod tables;
pub mod win;

pub use mem::{Mem, SndPtr};
pub use state::Snd;

/// The text of a panic payload (`&str` or `String`), for tests that assert which address a
/// forward stub or an unregistered dispatch names.
#[cfg(test)]
pub(crate) fn panic_text(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<&str>()
        .map(std::string::ToString::to_string)
        .or_else(|| e.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// Test fixtures shared by the unit tests of the decoders and unpack filters.
#[cfg(test)]
pub(crate) mod test_util;
