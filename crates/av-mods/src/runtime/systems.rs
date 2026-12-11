//! Systems: the units of work a mod adds to the game, or takes over from it.

use std::collections::BTreeMap;

use avenue_mod_api::SystemId;

use super::mods::Mods;
use super::slots::ModKey;
use super::state::{HookSet, Refused};
use crate::id::ModId;
use crate::screen::ModStatus;
use crate::world::BaseSystem;

/// A system a mod owns.
pub(crate) struct System {
    pub id: SystemId,
    pub owner: ModKey,
    /// The name of the game's system it takes over; `None` when it adds one.
    pub claim: Option<String>,
    /// It takes over a system of the game (or of an earlier mod) instead of adding one.
    pub replaced: bool,
}

/// A system of the game, kept from `bind_systems` so a mod enabled live is bound against the same list.
#[derive(Clone, Debug)]
pub(crate) struct OwnedBase {
    pub id: SystemId,
    pub name: String,
}

/// The id of a system a mod adds: the 32-bit FNV-1a hash of `"<mod id>/<name>"`.
#[must_use]
pub fn added_system_id(owner: &ModId, name: &str) -> SystemId {
    let text = format!("{}/{name}", owner.as_str());
    let hash = text.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    SystemId(hash)
}

/// Binds the systems one mod asks for: the ones it adds and the game's ones it takes over, or why it is refused.
pub(crate) fn bind_wanted(
    owner: &ModId,
    key: ModKey,
    wanted: &[(String, Option<String>)],
    taken: &BTreeMap<String, ModId>,
    base: &[OwnedBase],
) -> Result<(Vec<System>, Vec<String>), Refused> {
    let mut bound = Vec::new();
    let mut claims = Vec::new();
    for (name, replaces) in wanted {
        let Some(target) = replaces else {
            bound.push(System { id: added_system_id(owner, name), owner: key, claim: None, replaced: false });
            continue;
        };
        if let Some(by) = taken.get(target) {
            return Err(Refused::SystemTaken { name: target.clone(), by: by.clone() });
        }
        let Some(found) = base.iter().find(|system| system.name == *target) else {
            return Err(Refused::UnknownSystem { name: target.clone() });
        };
        bound.push(System { id: found.id, owner: key, claim: Some(target.clone()), replaced: true });
        claims.push(target.clone());
    }
    Ok((bound, claims))
}

impl Mods {
    /// Gives each mod its systems, once the game's own are known. A mod that wants a system that is taken, or
    /// that the game does not have, is refused whole.
    pub fn bind_systems(&mut self, base: &[BaseSystem<'_>]) {
        let mut taken: BTreeMap<String, ModId> = BTreeMap::new();
        self.base_systems =
            Some(base.iter().map(|system| OwnedBase { id: system.id, name: system.name.to_owned() }).collect());
        let base = self.base_systems.clone().unwrap_or_default();
        self.systems.clear();
        for key in self.order.clone() {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            loaded.owned_systems.clear();
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                continue;
            }
            let (bound, claims) = match bind_wanted(&loaded.id, key, &loaded.registration.systems, &taken, &base) {
                Ok(done) => done,
                Err(refused) => {
                    loaded.status = ModStatus::Refused(refused);
                    loaded.registration.subscribed = HookSet::default();
                    self.parts.drop_owner(key);
                    self.session.budget.release(key);
                    continue;
                }
            };
            for claim in claims {
                taken.insert(claim, loaded.id.clone());
            }
            loaded.owned_systems.extend(bound.iter().map(|system| system.id));
            self.systems.extend(bound);
        }
        self.refresh_subscribed();
    }

    /// The systems taken over by mods other than `except`, by the name of the game's system.
    pub(crate) fn taken_systems(&self, except: Option<ModKey>) -> BTreeMap<String, ModId> {
        self.systems
            .iter()
            .filter(|system| Some(system.owner) != except)
            .filter_map(|system| {
                let owner = self.loaded.get(system.owner)?;
                Some((system.claim.clone()?, owner.id.clone()))
            })
            .collect()
    }

    /// Whether a mod that is still running has taken over this system of the game.
    #[inline]
    #[must_use]
    pub fn replaces(&self, system: SystemId) -> bool {
        if self.systems.is_empty() {
            return false;
        }
        self.systems.iter().any(|entry| {
            entry.replaced
                && entry.id == system
                && self.loaded.get(entry.owner).is_some_and(|loaded| !loaded.is_disabled())
        })
    }
}
