//! What the runtime tells a mod about the operations this game does not run: the hooks with no call site, derived
//! from the API's support table (`avenue_mod_api::support`), and the load warnings for what a mod declares but the
//! game never does.

use avenue_mod_api::support::{OpId, Support, hook_support, site_support};
use avenue_mod_api::{DecisionSite, Hook};

use super::registration::Registration;
use crate::error::ModWarning;
use crate::id::ModId;

/// How many hooks the game never runs.
const UNWIRED_COUNT: usize = {
    let mut count = 0;
    let mut index = 0;
    while index < Hook::COUNT {
        if !hook_support(Hook::ALL[index]).runs() {
            count += 1;
        }
        index += 1;
    }
    count
};

/// The hooks the game has no call site for yet, in wire-id order: the ones `hook_support` does not say run. A mod
/// may subscribe to them (they stay in the API so they can be wired later without breaking compiled mods), but the
/// subscription never runs; the load warns about it.
pub const UNWIRED_HOOKS: [Hook; UNWIRED_COUNT] = {
    let mut hooks = [Hook::Tick; UNWIRED_COUNT];
    let mut next = 0;
    let mut index = 0;
    while index < Hook::COUNT {
        let hook = Hook::ALL[index];
        if !hook_support(hook).runs() {
            hooks[next] = hook;
            next += 1;
        }
        index += 1;
    }
    hooks
};

/// Whether the game calls the hook somewhere.
#[must_use]
pub fn is_wired(hook: Hook) -> bool {
    hook_support(hook).runs()
}

/// The load warnings for what `registration` asks of the game and the game never does: a subscription to an
/// unwired hook (`ModWarning::UnwiredHook`), and a decision site the game never asks (`ModWarning::Unsupported`).
/// The declarations stand, so the mod works unchanged once the game wires them.
pub(crate) fn warn_unsupported(registration: &Registration, id: &ModId, warnings: &mut Vec<ModWarning>) {
    for hook in UNWIRED_HOOKS {
        if registration.subscribed.contains(hook) {
            warnings.push(ModWarning::UnwiredHook { id: id.clone(), hook });
        }
    }
    for site in DecisionSite::ALL {
        if !registration.decisions.contains(site) {
            continue;
        }
        if let support @ (Support::DeclaredOnly(why) | Support::Rejected(why)) = site_support(site) {
            debug_assert!(!support.runs());
            warnings.push(ModWarning::Unsupported { id: id.clone(), op: OpId::Site(site), why });
        }
    }
}
