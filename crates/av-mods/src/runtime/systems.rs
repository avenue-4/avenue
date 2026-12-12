//! Systems: the units of work a mod adds to the game, or takes over from it.

use std::collections::{BTreeMap, BTreeSet};

use avenue_mod_api::support::SYSTEM_CATALOGUE;
use avenue_mod_api::{Hook, SystemId};

use super::mods::{LoadedMod, Mods};
use super::slots::ModKey;
use super::state::{HookSet, Refused};
use crate::discovery::Catalog;
use crate::error::ModError;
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

/// The game system whose search runs the synchronous `TripGoalCost` hook on the game thread: a mod replacing it and
/// a mod listening to that hook cannot run together (contract section 5).
const GOAL_COST_SLOT: &str = "traffic.routes@1";

/// Whether a registration claims the game system [`GOAL_COST_SLOT`].
fn claims_goal_cost_slot(wanted: &[(String, Option<String>)]) -> bool {
    wanted.iter().any(|(_name, replaces)| replaces.as_deref() == Some(GOAL_COST_SLOT))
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
/// the registered claims; a claim another bound mod already holds (`taken`: at boot a game system two mods claim has
/// already refused all its claimants, see [`Mods::bind_systems`], so this refuses a mod enabled live next to a
/// running holder, which keeps its claim); an added system's id already used by a game system or by another mod's
/// system (`used_ids`, which names the user).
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

/// The manifest of `id` in the catalogue.
fn manifest_in<'a>(catalog: &'a Catalog, id: &ModId) -> Option<&'a Manifest> {
    catalog.mods.iter().find(|available| available.manifest.id == *id).map(|available| &available.manifest)
}

/// The first dependency of `manifest` that it needs (not optionally) and that is in `down`, with why it is down.
fn needed_down(manifest: Option<&Manifest>, down: &BTreeMap<ModId, String>) -> Option<(ModId, String)> {
    manifest?
        .dependencies
        .iter()
        .filter(|dep| !dep.optional)
        .find_map(|dep| down.get(&dep.id).map(|why| (dep.id.clone(), why.clone())))
}

/// The first game system `owner` claims that other mods claim too, with those others in load order.
fn contest_of(
    owner: &ModId,
    wanted: &[(String, Option<String>)],
    contested: &BTreeMap<String, Vec<ModId>>,
) -> Option<(String, Vec<ModId>)> {
    wanted.iter().filter_map(|(_name, replaces)| replaces.as_ref()).find_map(|target| {
        let claimants = contested.get(target)?;
        claimants
            .contains(owner)
            .then(|| (target.clone(), claimants.iter().filter(|claimant| *claimant != owner).cloned().collect()))
    })
}

impl Mods {
    /// Gives each mod its systems, once the game's own are known. A mod whose systems are refused (see
    /// [`bind_wanted`]) is refused whole, and so is every mod that needs it (not optionally), directly or through
    /// another, naming it ([`Refused::DependencyRefused`]): a mod refused here did not load, as for the load's own
    /// check. A game system that more than one mod replaces is taken over by none of them: all its claimants are
    /// refused ([`Refused::SystemContested`]) and the game keeps its own (contract section 3 item 5).
    pub fn bind_systems(&mut self, base: &[BaseSystem<'_>]) {
        let mut taken: BTreeMap<String, ModId> = BTreeMap::new();
        self.base_systems =
            Some(base.iter().map(|system| OwnedBase { id: system.id, name: system.name.to_owned() }).collect());
        let base = self.base_systems.clone().unwrap_or_default();
        let contested = self.contested_claims(&base);
        let goal_cost = self.goal_cost_listener(None);
        let mut used_ids = base_ids(&base);
        // The mods refused here, with why: the mods needing them are refused in the same pass (a mod loads after
        // the mods it needs, so one walk of the order reaches every dependent after its dependency).
        let mut down: BTreeMap<ModId, String> = BTreeMap::new();
        self.systems.clear();
        for key in self.order.clone() {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            loaded.owned_systems.clear();
            loaded.stepped_systems.clear();
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                continue;
            }
            let manifest = manifest_in(&self.catalog, &loaded.id);
            let outcome = if let Some((dep, why)) = needed_down(manifest, &down) {
                let reason = format!("refused: {why}");
                self.problems.push(ModError::DependencyDown { id: loaded.id.clone(), dep: dep.clone(), why: reason });
                Err(Refused::DependencyRefused { dep, why })
            } else if let Some(subscriber) = claims_goal_cost_slot(&loaded.registration.systems)
                .then(|| {
                    let own = loaded.registration.subscribed.contains(Hook::TripGoalCost);
                    if own { Some(loaded.id.clone()) } else { goal_cost.clone() }
                })
                .flatten()
            {
                Err(Refused::TripGoalCostWithRouteProvider { subscriber, provider: loaded.id.clone() })
            } else if let Some((name, with)) = contest_of(&loaded.id, &loaded.registration.systems, &contested) {
                Err(Refused::SystemContested { name, with })
            } else {
                let claimant = Claimant {
                    owner: &loaded.id,
                    key,
                    wanted: &loaded.registration.systems,
                    grants: &loaded.capabilities,
                    providers: manifest.map(|manifest| manifest.providers.as_slice()).unwrap_or_default(),
                };
                bind_wanted(&claimant, &taken, &used_ids, &base)
            };
            let (bound, claims) = match outcome {
                Ok(done) => done,
                Err(refused) => {
                    down.insert(loaded.id.clone(), refused.to_string());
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
            for system in bound.iter().filter(|system| !system.replaced) {
                used_ids.insert(system.id.0, format!("{}/{}", loaded.id.as_str(), system.name));
            }
            assign_systems(loaded, &bound);
            self.systems.extend(bound);
        }
        // Only a refusal changes what the mods listen to; a boot with nothing refused (a vanilla one included) leaves
        // the subscriptions, the rules and the session revision as they were.
        if !down.is_empty() {
            self.refresh_subscribed();
        }
    }

    /// The game systems more than one loaded mod replaces, each with its claimants in load order. Only a claim that
    /// binds on its own counts (its registration, grant and providers pass [`bind_wanted`] with nothing taken), from
    /// a mod none of whose needed dependencies is refused on its own: an invalid claim is refused for itself and
    /// contests nothing. Nothing is changed.
    fn contested_claims(&self, base: &[OwnedBase]) -> BTreeMap<String, Vec<ModId>> {
        let nothing_taken = BTreeMap::new();
        let base_used = base_ids(base);
        let mut down: BTreeMap<ModId, String> = BTreeMap::new();
        let mut claimants: BTreeMap<String, Vec<ModId>> = BTreeMap::new();
        for key in &self.order {
            let Some(loaded) = self.loaded.get(*key) else { continue };
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                continue;
            }
            let manifest = manifest_in(&self.catalog, &loaded.id);
            if needed_down(manifest, &down).is_some() {
                down.insert(loaded.id.clone(), String::new());
                continue;
            }
            let claimant = Claimant {
                owner: &loaded.id,
                key: *key,
                wanted: &loaded.registration.systems,
                grants: &loaded.capabilities,
                providers: manifest.map(|manifest| manifest.providers.as_slice()).unwrap_or_default(),
            };
            match bind_wanted(&claimant, &nothing_taken, &base_used, base) {
                Ok((_bound, claims)) => {
                    for claim in claims {
                        claimants.entry(claim).or_default().push(loaded.id.clone());
                    }
                }
                Err(_) => {
                    down.insert(loaded.id.clone(), String::new());
                }
            }
        }
        claimants.retain(|_slot, ids| ids.len() > 1);
        claimants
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
        if let Some(refused) = self.goal_cost_conflict(loaded, replacing) {
            return Some(Err(refused));
        }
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

    /// The first running mod other than `except` that listens to `TripGoalCost`, in load order.
    fn goal_cost_listener(&self, except: Option<ModKey>) -> Option<ModId> {
        self.order.iter().filter(|key| Some(**key) != except).find_map(|key| {
            let loaded = self.loaded.get(*key)?;
            (loaded.is_active() && loaded.registration.subscribed.contains(Hook::TripGoalCost))
                .then(|| loaded.id.clone())
        })
    }

    /// Why a mod being enabled live cannot run next to the running ones: it replaces [`GOAL_COST_SLOT`] while a mod
    /// listens to `TripGoalCost` (or it does both), or it listens to the hook while a mod holds the slot.
    fn goal_cost_conflict(&self, loaded: &LoadedMod, replacing: Option<ModKey>) -> Option<Refused> {
        let listens = loaded.registration.subscribed.contains(Hook::TripGoalCost);
        if claims_goal_cost_slot(&loaded.registration.systems) {
            let subscriber = if listens { Some(loaded.id.clone()) } else { self.goal_cost_listener(replacing) }?;
            return Some(Refused::TripGoalCostWithRouteProvider { subscriber, provider: loaded.id.clone() });
        }
        if !listens {
            return None;
        }
        let provider = self.systems.iter().find_map(|system| {
            let holds = system.replaced && system.claim.as_deref() == Some(GOAL_COST_SLOT);
            (holds && Some(system.owner) != replacing).then(|| self.loaded.get(system.owner)).flatten()
        })?;
        Some(Refused::TripGoalCostWithRouteProvider { subscriber: loaded.id.clone(), provider: provider.id.clone() })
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
