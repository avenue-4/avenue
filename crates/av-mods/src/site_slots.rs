//! The light slot sites of the game: what an algorithm boundary calls when a mod may own the algorithm. The owner of
//! the slot gets one typed provider frame on its main instance and answers one frame; nobody else hears of it (see
//! `Mods::slot_call`). They reach the installed session like the sites of `crate::site`.
//!
//! When no loaded mod owns the slot, a site reads the thread's session without taking it and answers
//! [`SlotAnswer::Unclaimed`]: the closure that would build the facts never runs, so a game without an owner computes
//! exactly what it did. The check does not hang on `crate::site::active`, which turns false when every mod is off:
//! an owner switched off for a fault still holds the slot, and the site answers [`SlotAnswer::Paused`], never the
//! game's own algorithm. A site called from inside a mod's call (the session taken) finds no owner.

use avenue_mod_api::SystemId;
use avenue_mod_api::provider::economy::validate_modifiers;
use avenue_mod_api::provider::schema::{DemandAnswer, DemandModifiersRecord, DemandModifiersReply, ProviderOp};
use avenue_mod_api::wire::from_bytes;

use crate::runtime::slot_call::SlotFault;
use crate::thread_state::THREAD_STATE;

/// The economy slot, as the game's system catalogue names it.
pub const ECONOMY_DEMAND: &str = "economy.demand@1";

/// The system id of [`ECONOMY_DEMAND`], the one `Mods::replaces` answers for.
#[must_use]
pub fn economy_demand_system() -> SystemId {
    crate::runtime::systems::base_system_id(ECONOMY_DEMAND)
}

/// What a light slot site does this time.
#[derive(Clone, Debug, PartialEq)]
pub enum SlotAnswer<T> {
    /// No mod owns the slot: the game runs its own algorithm. The facts were never built.
    Unclaimed,
    /// The owner left this update to the game: the game runs its own algorithm once.
    Delegate,
    /// The owner's answer, checked against the facts it answers.
    Values(T),
    /// The owner holds the slot but faulted (now or before) and is switched off: the game skips this update and keeps
    /// what was last committed. The game's own algorithm does not silently resume.
    Paused,
}

/// The tax and economy modifier update of the demand simulator: the owner's modifiers for the blocks `facts` builds.
/// The answer is decoded and checked with the slot's own rules (`validate_modifiers`) before it comes back; values
/// arrive in milli fixed point, one per block of the facts, in block order.
pub fn economy_demand(facts: impl FnOnce() -> DemandModifiersRecord) -> SlotAnswer<DemandModifiersReply> {
    let system = economy_demand_system();
    if !claimed(system) {
        return SlotAnswer::Unclaimed;
    }
    let answer = crate::site::with_session(|mods, world, _out| {
        mods.slot_call(world, system, ProviderOp::DemandModifiers, facts, |facts, payload| {
            let reply = from_bytes::<DemandModifiersReply>(payload)
                .map_err(|error| format!("the answer does not decode: {error:?}"))?;
            validate_modifiers(facts, &reply).map_err(|fault| fault.why().to_owned())?;
            Ok(reply)
        })
    });
    settle(answer)
}

/// Whether a loaded mod of the thread's session holds `system`, read without taking the session.
fn claimed(system: SystemId) -> bool {
    THREAD_STATE.with(|tls| {
        tls.session.try_borrow().is_ok_and(|session| session.as_ref().is_some_and(|s| s.mods.replaces(system)))
    })
}

/// What a site does with the outcome of a slot call (`None`: no session).
fn settle(answer: Option<Result<DemandModifiersReply, SlotFault>>) -> SlotAnswer<DemandModifiersReply> {
    match answer {
        None | Some(Err(SlotFault::NotOwned)) => SlotAnswer::Unclaimed,
        Some(Ok(reply)) => match reply.kind {
            DemandAnswer::Delegate => SlotAnswer::Delegate,
            DemandAnswer::Values => SlotAnswer::Values(reply),
        },
        Some(Err(_)) => SlotAnswer::Paused,
    }
}
