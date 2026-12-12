//! The light slot call (API 1.3, decision R1): the game asks the owner of a light slot (one that reads no route
//! projection, such as `economy.demand@1`) for its answer at the algorithm boundary, synchronously, on the game
//! thread. One typed provider frame goes to the owner's main instance on [`Hook::Provider`] and one frame comes back.
//! Only the owner is called: the provider hook is closed to subscribers, so no other mod hears of it.
//!
//! The call lends a read-only view (no command can land in the middle of the game's algorithm), runs under the
//! per-call fuel and deadline like any hook, and is counted, timed and charged to the owner. A trap, a cut, an error
//! reply, a frame that does not echo the request, or an answer the slot's rules refuse switches the owner off with
//! the reason in its log; it keeps its claim (`Mods::replaces`), so the game's algorithm does not silently resume.

use std::time::Instant;

use avenue_mod_api::provider::schema::{
    ENVELOPE_VERSION, Envelope, ErrorCode, ErrorRecord, ProviderOp, ProviderReply, read_frame, write_frame,
};
use avenue_mod_api::wire::from_bytes;
use avenue_mod_api::{Hook, SystemId, Wire};

use super::host::ViewImpl;
use super::mods::{Instance, LoadedMod, Mods};
use super::slots::ModKey;
use super::state::Disabled;
use super::{Session, budget, disable};
use crate::manifest::Capability;
use crate::wasm::{CutCause, Lend};
use crate::world::WorldView;

/// Why a light slot call gave no answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SlotFault {
    /// No loaded mod holds the slot: the game runs its own algorithm.
    #[error("no mod holds the slot")]
    NotOwned,
    /// The owner is switched off (it faulted before) and keeps its claim: the work pauses.
    #[error("the owner is switched off")]
    OwnerDisabled,
    /// The call trapped, ran out of fuel or time, or the owner cannot take a provider frame.
    #[error("the call failed: {0}")]
    Trap(String),
    /// The owner answered an error frame with this code, or a frame that does not answer the request.
    #[error("the reply was refused: {}", .0.name())]
    BadReply(ErrorCode),
    /// The answer decoded as a frame but the slot's rules refuse it.
    #[error("the answer was refused: {0}")]
    Refused(String),
}

/// The text of a cut call.
fn cut_text(cause: CutCause) -> String {
    match cause {
        CutCause::Fuel => "it ran out of fuel".to_owned(),
        CutCause::Epoch => "it ran past its deadline".to_owned(),
        CutCause::Trap(message) => format!("it trapped: {message}"),
    }
}

/// The payload of `reply` when it answers `request` with the reply of `op`: the same city, generation and sequence,
/// one part, and the op's reply tag.
///
/// # Errors
/// [`SlotFault::BadReply`]: the frame is refused ([`read_frame`]), does not echo the request, is an error frame (with
/// the guest's code), or carries another operation.
fn check_reply<'r>(request: &Envelope, op: ProviderOp, reply: &'r [u8]) -> Result<&'r [u8], SlotFault> {
    let (echo, payload) = read_frame(reply).map_err(SlotFault::BadReply)?;
    if (echo.city, echo.generation, echo.sequence, echo.part, echo.count)
        != (request.city, request.generation, request.sequence, 0, 1)
    {
        return Err(SlotFault::BadReply(ErrorCode::BadEnvelope));
    }
    if echo.op == ProviderReply::Error.tag() {
        let code = from_bytes::<ErrorRecord>(payload).ok().and_then(|error| ErrorCode::from_raw(error.code));
        return Err(SlotFault::BadReply(code.unwrap_or(ErrorCode::ProviderError)));
    }
    if echo.op != 0x8000 | op.tag() {
        return Err(SlotFault::BadReply(ErrorCode::UnknownOp));
    }
    Ok(payload)
}

impl Mods {
    /// The load holding the game system `system`, with the `<slot>@<major>` it claims.
    fn slot_owner(&self, system: SystemId) -> Option<(ModKey, String)> {
        let entry = self.systems.iter().find(|entry| entry.replaced && entry.id == system)?;
        self.loaded.get(entry.owner)?;
        Some((entry.owner, entry.claim.clone().unwrap_or_default()))
    }

    /// Sends one `op` frame carrying what `payload` builds to the owner of `system` (its main instance, on
    /// [`Hook::Provider`]) and gives what `accept` makes of the facts and the reply's payload. Owner-only, never a
    /// subscriber walk; `payload` is built only when the call happens. The frame's generation is the owner's load,
    /// its sequence the owner's call count (strictly increasing per load), its tick the session's step, its city 0
    /// (a light slot keeps no state between calls).
    ///
    /// # Errors
    /// [`SlotFault::NotOwned`] and [`SlotFault::OwnerDisabled`] before any call. A failed call, a refused reply or an
    /// answer `accept` refuses switch the owner off, which keeps its claim.
    pub(crate) fn slot_call<P: Wire, T>(
        &mut self,
        world: &dyn WorldView,
        system: SystemId,
        op: ProviderOp,
        payload: impl FnOnce() -> P,
        accept: impl FnOnce(&P, &[u8]) -> Result<T, String>,
    ) -> Result<T, SlotFault> {
        let (key, slot) = self.slot_owner(system).ok_or(SlotFault::NotOwned)?;
        let loaded = self.loaded.get_mut(key).ok_or(SlotFault::NotOwned)?;
        if !loaded.is_active() {
            return Err(SlotFault::OwnerDisabled);
        }
        let facts = payload();
        loaded.stats.calls += 1;
        let header = Envelope {
            version: ENVELOPE_VERSION,
            op: op.tag(),
            generation: u64::from(key.generation()),
            sequence: loaded.stats.calls,
            tick: self.session.step,
            part: 0,
            count: 1,
            ..Envelope::default()
        };
        let mut frame = Vec::new();
        write_frame(header.clone(), &facts, &mut frame)
            .map_err(|code| SlotFault::Refused(format!("the facts do not fit one frame: {}", code.name())))?;
        let started = Instant::now();
        let outcome = call_owner(loaded, world, &self.session, &frame);
        let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let fuel = outcome.as_ref().ok().and_then(|(_, fuel)| *fuel);
        loaded.stats.time_us = loaded.stats.time_us.saturating_add(elapsed_us);
        loaded.stats.max_call_us = loaded.stats.max_call_us.max(u32::try_from(elapsed_us).unwrap_or(u32::MAX));
        let charged = budget::charge_of(self.session.timing, elapsed_us, fuel);
        budget::charge(&mut self.session, key, loaded, charged);
        let counters = &mut self.session.counters;
        counters.calls += 1;
        counters.bytes_in += u64::try_from(frame.len()).unwrap_or(u64::MAX);
        if let Ok((reply, _)) = &outcome {
            counters.bytes_out += u64::try_from(reply.len()).unwrap_or(u64::MAX);
        }
        let answer = outcome.map_err(SlotFault::Trap).and_then(|(reply, _)| {
            let payload = check_reply(&header, op, &reply)?;
            accept(&facts, payload).map_err(SlotFault::Refused)
        });
        if let Err(fault) = &answer {
            disable(&mut self.session, key, loaded, Disabled::SlotFailed { slot, why: fault.to_string() });
            self.refresh_if_dirty();
        }
        answer
    }
}

/// One provider frame through the owner's main instance with a read-only view lent: the reply's bytes and the fuel
/// used, or why the call gave none.
fn call_owner(
    loaded: &mut LoadedMod,
    world: &dyn WorldView,
    session: &Session,
    frame: &[u8],
) -> Result<(Vec<u8>, Option<u64>), String> {
    let sim_read = loaded.allows(Capability::SimRead);
    let camera = loaded.allows(Capability::Camera);
    let LoadedMod { id, instance, values, shown, store, .. } = loaded;
    let shown = shown.as_ref().unwrap_or(&*values);
    let view = ViewImpl {
        world,
        values: shown,
        store: &*store,
        sim_read,
        camera,
        owner: id.as_str(),
        read_models: &session.interfaces.models,
        grid_pages: &session.grid_pages,
    };
    match instance {
        Instance::Wasm { instance: guest, .. } => guest
            .call_with(Hook::Provider, frame, Lend::View(&view), <[u8]>::to_vec)
            .map(|(reply, fuel)| (reply, Some(fuel)))
            .map_err(|cut| cut_text(cut.cause)),
        Instance::Native(_) | Instance::Content => Err("it holds the slot but is not a wasm module".to_owned()),
    }
}
