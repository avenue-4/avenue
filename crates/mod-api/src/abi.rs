//! The calling convention between the host and a wasm guest, shared by both sides.
//!
//! The ABI revision is independent of the API line: the API line is the data contract (hooks, events, commands),
//! the ABI is how a call crosses. A guest that exports no `mod_abi` speaks [`ABI_V1`]: `mod_alloc`, `mod_call`,
//! `mod_free`, three or four crossings per call. A guest that answers [`ABI_V2`] also exports an inbox the host
//! writes events into and `mod_call2(hook, length)`, which answers a borrowed `(pointer, length)`: one crossing per
//! call and no host allocation. An event larger than the inbox still goes the v1 way, which a v2 guest keeps.
//!
//! With [`ABI_FLAG_BATCHED_NOTICES`] the host may gather the batchable notices ([`Hook::is_batchable`]) a guest gets
//! within a tick and deliver them in one `mod_call2(BATCH_HOOK, length)`: a sequence of [`BatchHeader`]s, each
//! followed by `count` records of that hook's event in the `Wire` layout. [`push_batch`] writes one,
//! [`deliver_batch`] reads them back into the notice methods of [`Hooks`].

use crate::events::{CommuteTripEvent, ObjectChangeEvent, TrafficNetworkEvent, VehicleDespawnEvent};
use crate::hooks::{Hook, Hooks};
use crate::host::SimHost;
use crate::wire::{Wire, WireError, wire_struct};
use crate::world_events::{BuildingPlacedEvent, LotEvent, NetworkChangedEvent, ZoneChangedEvent};

/// The calling convention of a guest that exports no `mod_abi`.
pub const ABI_V1: u32 = 1;
/// One crossing per call: an inbox the host writes into and a borrowed answer.
pub const ABI_V2: u32 = 2;
/// In the answer of `mod_abi`: the guest takes batched notices through [`BATCH_HOOK`].
pub const ABI_FLAG_BATCHED_NOTICES: u32 = 1 << 16;

/// `() -> u32`: the guest's ABI revision in the low half, flags in the high half.
pub const EXPORT_ABI: &str = "mod_abi";
/// `() -> u64`: `pack(pointer, capacity)` of the guest's inbox, fixed for the life of the instance.
pub const EXPORT_INBOX: &str = "mod_inbox";
/// `(hook, length) -> u64`: runs the hook on the first `length` bytes of the inbox; answers `pack(pointer, length)`
/// of an answer borrowed until the next call into the guest (the host never frees it), 0 for no answer.
pub const EXPORT_CALL2: &str = "mod_call2";
/// `(site, a0, a1, a2, a3, current) -> i64` (`u32`, five `i64`): a scalar decision folded through the guest's
/// [`Hooks::decide`]; see [`crate::decide`].
pub const EXPORT_DECIDE: &str = "avenue_decide";

/// The size of a v2 guest's inbox.
pub const INBOX_BYTES: u32 = 64 << 10;
/// The hook number of a batch of notices; no hook has it.
pub const BATCH_HOOK: u32 = u32::MAX;

/// The revision part of a `mod_abi` answer.
#[must_use]
pub const fn revision(abi: u32) -> u32 {
    abi & 0xFFFF
}

/// Whether a `mod_abi` answer asks for batched notices.
#[must_use]
pub const fn batches_notices(abi: u32) -> bool {
    abi & ABI_FLAG_BATCHED_NOTICES != 0
}

/// A guest pointer and a length in one `u64`: the pointer in the high half.
#[must_use]
pub const fn pack(pointer: u32, length: u32) -> u64 {
    ((pointer as u64) << 32) | length as u64
}

/// The pointer and the length of [`pack`].
#[must_use]
// Each half is meant to keep only its own 32 bits.
#[allow(clippy::cast_possible_truncation)]
pub const fn unpack(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

/// The head of one run of records in a batch: the hook's wire id and how many of its events follow.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BatchHeader {
    pub hook: u32,
    pub count: u32,
}

impl BatchHeader {
    /// The bytes of a header on the wire, the same as its `#[repr(C)]` size.
    pub const BYTES: usize = 8;
}

wire_struct!(BatchHeader { hook, count });

/// Why a batch was not delivered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BatchError {
    /// The bytes did not decode.
    Wire(WireError),
    /// A header names a hook that is never batched (or no hook at all).
    NotBatchable(u32),
}

impl From<WireError> for BatchError {
    fn from(error: WireError) -> Self {
        BatchError::Wire(error)
    }
}

impl std::fmt::Display for BatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BatchError::Wire(error) => write!(f, "a batch does not decode: {error}"),
            BatchError::NotBatchable(hook) => write!(f, "hook {hook} is never batched"),
        }
    }
}

impl std::error::Error for BatchError {}

/// Appends one run of a batch: the header of `hook`, then every event in order.
pub fn push_batch<E: Wire>(out: &mut Vec<u8>, hook: Hook, events: &[E]) {
    let count = u32::try_from(events.len()).unwrap_or(u32::MAX);
    BatchHeader { hook: hook.wire_id(), count }.encode(out);
    for event in events.iter().take(count as usize) {
        event.encode(out);
    }
}

/// Delivers every event of a batch to the notice methods of `hooks`, in the order written; the number delivered.
/// Events before a bad record are delivered; the rest are not.
///
/// # Errors
/// [`BatchError`] when a header names a hook that is not batchable or the bytes end early.
pub fn deliver_batch(hooks: &dyn Hooks, host: &mut dyn SimHost, batch: &[u8]) -> Result<usize, BatchError> {
    let mut input = batch;
    let mut delivered = 0;
    while !input.is_empty() {
        let header = BatchHeader::decode(&mut input)?;
        let hook = Hook::from_index(header.hook)
            .filter(|hook| hook.is_batchable())
            .ok_or(BatchError::NotBatchable(header.hook))?;
        for _ in 0..header.count {
            deliver_one(hooks, host, hook, &mut input)?;
            delivered += 1;
        }
    }
    Ok(delivered)
}

// A guest routes the records of its Part adapters to its Parts; a native mod has none.
#[cfg(any(target_arch = "wasm32", test))]
use crate::guest::object_changed;

/// A native mod's object record: straight to its notice method (native Parts are called by the host).
#[cfg(not(any(target_arch = "wasm32", test)))]
fn object_changed(hooks: &dyn Hooks, host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
    hooks.object_changed(host, e);
}

/// Decodes one event of `hook` from the front of `input` and runs its notice method.
fn deliver_one(hooks: &dyn Hooks, host: &mut dyn SimHost, hook: Hook, input: &mut &[u8]) -> Result<(), BatchError> {
    match hook {
        Hook::VehicleDespawn => hooks.vehicle_despawn(host, &mut VehicleDespawnEvent::decode(input)?),
        Hook::CommuteTrip => hooks.commute_trip(host, &mut CommuteTripEvent::decode(input)?),
        Hook::TrafficNetwork => hooks.traffic_network(host, &mut TrafficNetworkEvent::decode(input)?),
        Hook::LotDeveloped => hooks.lot_developed(host, &mut LotEvent::decode(input)?),
        Hook::LotAbandoned => hooks.lot_abandoned(host, &mut LotEvent::decode(input)?),
        Hook::LotDemolished => hooks.lot_demolished(host, &mut LotEvent::decode(input)?),
        Hook::ZoneChanged => hooks.zone_changed(host, &mut ZoneChangedEvent::decode(input)?),
        Hook::NetworkChanged => hooks.network_changed(host, &mut NetworkChangedEvent::decode(input)?),
        Hook::BuildingPlaced => hooks.building_placed(host, &mut BuildingPlacedEvent::decode(input)?),
        Hook::ObjectChanged => object_changed(hooks, host, &mut ObjectChangeEvent::decode(input)?),
        other => return Err(BatchError::NotBatchable(other.wire_id())),
    }
    Ok(())
}
