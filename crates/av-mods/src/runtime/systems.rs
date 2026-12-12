//! Systems: the units of work a mod adds to the game, or takes over from it.

use std::collections::{BTreeMap, BTreeSet};

use avenue_mod_api::SystemId;
use avenue_mod_api::support::SYSTEM_CATALOGUE;

use super::mods::{LoadedMod, Mods};
use super::slots::ModKey;
use super::state::{HookSet, Refused};
use crate::id::ModId;
use crate::manifest::{Capability, Manifest, Provider};
use crate::screen::ModStatus;
use crate::world::BaseSystem;

/// A system a mod owns.
pub(crate) struct System {
    pub id: SystemId,
    pub owner: ModKey,
    /// The name the mod registered it under.
    pub name: String,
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
    SystemId(fnv1a(&format!("{}/{name}", owner.as_str())))
}

/// The id of a game system of the catalogue: the 32-bit FNV-1a hash of its `<slot>@<major>`. A mod id never holds
/// `@`, so it never equals the text an added system's id is hashed from; a hash collision is still refused at binding.
#[must_use]
pub fn base_system_id(slot: &str) -> SystemId {
    SystemId(fnv1a(slot))
}

fn fnv1a(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// What one mod asks to bind: its registered systems, its grants and the `[[providers]]` of its manifest.
pub(crate) struct Claimant<'a> {
    pub owner: &'a ModId,
    pub key: ModKey,
    pub wanted: &'a [(String, Option<String>)],
    pub grants: &'a BTreeSet<Capability>,
    pub providers: &'a [Provider],
}

/// Binds the systems one mod asks for: the ones it adds and the game's ones it takes over, or why it is refused.
/// The checks run in this order, all within the one registration before any comparison with other mods: a name or a
/// claim twice; a claimed system the game does not have; the claim's grant; the manifest's `[[providers]]` against
/// the registered claims; a claim another mod holds (the first claim in load order keeps it); an added system's id
/// already used by a game system or by another mod's system (`used_ids`, which names the user).
pub(crate) fn bind_wanted(
    claimant: &Claimant<'_>,
    taken: &BTreeMap<String, ModId>,
    used_ids: &BTreeMap<u32, String>,
    base: &[OwnedBase],
) -> Result<(Vec<System>, Vec<String>), Refused> {
    let wanted = claimant.wanted;
    for (at, (name, replaces)) in wanted.iter().enumerate() {
        let earlier = &wanted[..at];
        if earlier.iter().any(|(seen, _)| seen == name) {
            return Err(Refused::DuplicateSystem { name: name.clone() });
        }
        if let Some(target) = replaces
            && earlier.iter().any(|(_, seen)| seen.as_ref() == Some(target))
        {
            return Err(Refused::DuplicateSystem { name: target.clone() });
        }
    }
    let mut bound = Vec::new();
    let mut claims = Vec::new();
    for (name, replaces) in wanted {
        let Some(target) = replaces else { continue };
        let Some(found) = base.iter().find(|system| system.name == *target) else {
            return Err(Refused::UnknownSystem { name: target.clone() });
        };
        let grant = Capability::replacement_grant(target);
        if !grant.is_some_and(|grant| claimant.grants.contains(&grant)) {
            let slot = target.split_once('@').map_or(target.as_str(), |(slot, _major)| slot);
            return Err(Refused::MissingSystemGrant {
                name: target.clone(),
                needed: format!("replace-{}", slot.replace('.', "-")),
            });
        }
        if !claimant.providers.iter().any(|provider| provider.name == *name && provider.replaces == *target) {
            return Err(Refused::ProviderMismatch { name: name.clone(), replaces: target.clone() });
        }
        bound.push(System {
            id: found.id,
            owner: claimant.key,
            name: name.clone(),
            claim: Some(target.clone()),
            replaced: true,
        });
        claims.push(target.clone());
    }
    if let Some(provider) = claimant.providers.iter().find(|provider| {
        !wanted.iter().any(|(name, replaces)| *name == provider.name && replaces.as_ref() == Some(&provider.replaces))
    }) {
        return Err(Refused::ProviderMismatch { name: provider.name.clone(), replaces: provider.replaces.clone() });
    }
    if let Some(target) = claims.iter().find(|target| taken.contains_key(*target)) {
        let by = taken.get(target).cloned().unwrap_or_else(|| claimant.owner.clone());
        return Err(Refused::SystemTaken { name: target.clone(), by });
    }
    for (name, replaces) in wanted {
        if replaces.is_some() {
            continue;
        }
        let id = added_system_id(claimant.owner, name);
        if let Some(with) = used_ids.get(&id.0) {
            return Err(Refused::SystemIdCollision { name: name.clone(), id: id.0, with: with.clone() });
        }
        bound.push(System { id, owner: claimant.key, name: name.clone(), claim: None, replaced: false });
    }
    Ok((bound, claims))
}

/// Gives a load the systems bound to it: it owns all of them, and only the ones it adds are stepped. A replacement
/// is driven by the game's own boundary, never by `SystemStep`.
pub(crate) fn assign_systems(loaded: &mut LoadedMod, bound: &[System]) {
    loaded.owned_systems = bound.iter().map(|system| system.id).collect();
    loaded.stepped_systems = bound.iter().filter(|system| !system.replaced).map(|system| system.id).collect();
}

/// The ids in use before any mod binds (by the number of their `SystemId`): the game's systems, by name.
fn base_ids(base: &[OwnedBase]) -> BTreeMap<u32, String> {
    base.iter().map(|system| (system.id.0, format!("the game system {}", system.name))).collect()
}

impl Mods {
    /// Gives each mod its systems, once the game's own are known. A mod whose systems are refused (see
    /// [`bind_wanted`]) is refused whole.
    pub fn bind_systems(&mut self, base: &[BaseSystem<'_>]) {
        let mut taken: BTreeMap<String, ModId> = BTreeMap::new();
        self.base_systems =
            Some(base.iter().map(|system| OwnedBase { id: system.id, name: system.name.to_owned() }).collect());
        let base = self.base_systems.clone().unwrap_or_default();
        let mut used_ids = base_ids(&base);
        let mut refused_any = false;
        self.systems.clear();
        for key in self.order.clone() {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            loaded.owned_systems.clear();
            loaded.stepped_systems.clear();
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                continue;
            }
            let providers = self
                .catalog
                .mods
                .iter()
                .find(|available| available.manifest.id == loaded.id)
                .map(|available| available.manifest.providers.as_slice())
                .unwrap_or_default();
            let claimant = Claimant {
                owner: &loaded.id,
                key,
                wanted: &loaded.registration.systems,
                grants: &loaded.capabilities,
                providers,
            };
            let (bound, claims) = match bind_wanted(&claimant, &taken, &used_ids, &base) {
                Ok(done) => done,
                Err(refused) => {
                    loaded.status = ModStatus::Refused(refused);
                    loaded.registration.subscribed = HookSet::default();
                    self.parts.drop_owner(key);
                    self.session.budget.release(key);
                    refused_any = true;
                    continue;
                }
            };
            for claim in claims {
                taken.insert(claim, loaded.id.clone());
            }
            for system in bound.iter().filter(|system| !system.replaced) {
                used_ids.insert(system.id.0, format!("{}/{}", loaded.id.as_str(), system.name));
            }
            assign_systems(loaded, &bound);
            self.systems.extend(bound);
        }
        // Only a refusal changes what the mods listen to; a boot with nothing refused (a vanilla one included) leaves
        // the subscriptions, the rules and the session revision as they were.
        if refused_any {
            self.refresh_subscribed();
        }
    }

    /// [`Mods::bind_systems`] against the game's system catalogue (`avenue_mod_api::support::SYSTEM_CATALOGUE`), each
    /// system under [`base_system_id`] of its `<slot>@<major>`. The boot calls it before the mods hear `Enabled`, so
    /// a mod owns its systems from its first hook on.
    pub fn bind_base_catalogue(&mut self) {
        let base: Vec<BaseSystem<'static>> = SYSTEM_CATALOGUE
            .iter()
            .map(|&(slot, _support)| BaseSystem { id: base_system_id(slot), name: slot })
            .collect();
        self.bind_systems(&base);
    }

    /// Binds a mod being enabled live against the game's systems given at boot, the claims of the running mods and
    /// the ids they use (all but `replacing`'s). `None` before `bind_systems` gave the game's systems.
    pub(crate) fn bind_live(
        &self,
        loaded: &LoadedMod,
        manifest: &Manifest,
        replacing: Option<ModKey>,
    ) -> Option<Result<(Vec<System>, Vec<String>), Refused>> {
        let base = self.base_systems.as_ref()?;
        let taken = self.taken_systems(replacing);
        let mut used_ids = base_ids(base);
        for system in self.systems.iter().filter(|system| !system.replaced && Some(system.owner) != replacing) {
            let owner = self.loaded.get(system.owner).map_or("?", |owner| owner.id.as_str());
            used_ids.insert(system.id.0, format!("{owner}/{}", system.name));
        }
        let claimant = Claimant {
            owner: &loaded.id,
            key: ModKey::DANGLING,
            wanted: &loaded.registration.systems,
            grants: &loaded.capabilities,
            providers: &manifest.providers,
        };
        Some(bind_wanted(&claimant, &taken, &used_ids, base))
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

    /// Whether a loaded mod has taken over this system of the game. An owner that was switched off for a fault keeps
    /// its claim: the game's own algorithm does not silently resume, the work pauses until the profile changes. A
    /// key that names no load any more (an unloaded generation) holds nothing.
    #[inline]
    #[must_use]
    pub fn replaces(&self, system: SystemId) -> bool {
        if self.systems.is_empty() {
            return false;
        }
        self.systems.iter().any(|entry| entry.replaced && entry.id == system && self.loaded.get(entry.owner).is_some())
    }
}
