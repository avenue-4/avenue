//! Systems: the units of work a mod adds to the game, or takes over from it.

use std::collections::{BTreeMap, BTreeSet};

use avenue_mod_api::support::SYSTEM_CATALOGUE;
use avenue_mod_api::{Hook, SystemId};

use super::attachments::Parked;
use super::mods::{LoadedMod, Mods};
use super::slots::ModKey;
use super::state::{HookSet, Refused};
use crate::discovery::Catalog;
use crate::error::ModError;
use crate::id::ModId;
use crate::manifest::{Capability, Manifest, Provider, Ruleset};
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
    /// refused ([`Refused::SystemContested`]) and the game keeps its own (contract section 3 item 5). Then the
    /// rulesets are checked ([`Mods::check_rulesets`]).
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
        self.check_rulesets(&mut down);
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

    /// The rulesets of the running mods, once their systems are bound. More than one: every ruleset package is
    /// refused ([`Refused::RulesetConflict`]), naming the others. One: each slot it pins must be owned by the mod it
    /// names, or the package is refused ([`Refused::RulesetProviderMissing`]). Every mod that needs a refused package
    /// (not optionally) is refused with it, its systems dropped, and `down` gains them all. With no ruleset (a vanilla
    /// boot included) nothing is read or changed.
    fn check_rulesets(&mut self, down: &mut BTreeMap<ModId, String>) {
        let rulesets: Vec<(ModKey, ModId, &Ruleset)> = self
            .order
            .iter()
            .filter_map(|key| {
                let loaded = self.loaded.get(*key)?;
                let ruleset = matches!(loaded.status, ModStatus::Loaded(_))
                    .then(|| manifest_in(&self.catalog, &loaded.id)?.ruleset.as_ref())
                    .flatten()?;
                Some((*key, loaded.id.clone(), ruleset))
            })
            .collect();
        let refusals: Vec<(ModKey, Refused)> = match rulesets.as_slice() {
            [] => return,
            [(key, _id, ruleset)] => {
                self.ruleset_selection(ruleset, None).map(|refused| (*key, refused)).into_iter().collect()
            }
            several => several
                .iter()
                .map(|(key, id, ruleset)| {
                    let with = several.iter().filter(|(_, other, _)| other != id).map(|(_, other, _)| other.clone());
                    (*key, Refused::RulesetConflict { ruleset: ruleset.id.clone(), with: with.collect() })
                })
                .collect(),
        };
        if refusals.is_empty() {
            return;
        }
        for (key, refused) in refusals {
            self.refuse_bound(key, refused, down);
        }
        self.refuse_needing(down, false);
    }

    /// Refuses every bound mod that needs (not optionally) a mod `down` names, with [`Refused::DependencyRefused`],
    /// adding it to `down` (one walk of the load order reaches every dependent after its dependency). With `park`,
    /// each one's saved state of the city is parked first, so a save still holds it and it comes back with the mod.
    fn refuse_needing(&mut self, down: &mut BTreeMap<ModId, String>, park: bool) {
        for key in self.order.clone() {
            let Some(loaded) = self.loaded.get(key) else { continue };
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                continue;
            }
            if let Some((dep, why)) = needed_down(manifest_in(&self.catalog, &loaded.id), down) {
                let reason = format!("refused: {why}");
                self.problems.push(ModError::DependencyDown { id: loaded.id.clone(), dep: dep.clone(), why: reason });
                if park {
                    self.park_state(key);
                }
                self.refuse_bound(key, Refused::DependencyRefused { dep, why }, down);
            }
        }
    }

    /// Moves the saved state of the city of the load `key` to the parked states: a save writes it from there, and the
    /// next load of the mod takes it back (as for a mod disabled live).
    fn park_state(&mut self, key: ModKey) {
        let Some(loaded) = self.loaded.get_mut(key) else { return };
        let store = std::mem::take(&mut loaded.store);
        let generator = loaded.generator.clone();
        self.parked.insert(loaded.id.clone(), Parked { store, generator });
    }

    /// Re-checks the running ruleset after a live change took a system from a mod (a provider reloaded into code that
    /// no longer takes the slot over, or unloaded). When a slot it pins is no longer owned by the mod it names, the
    /// ruleset pauses: its package is refused in place with [`Refused::RulesetProviderMissing`] (it hears no hook and
    /// owns nothing; its saved state is parked), the mods that need it are refused with it, and each gets a
    /// diagnostic in the returned list. Nothing is read or changed before the systems are bound or with no ruleset
    /// running.
    pub(crate) fn pause_ruleset_without_provider(&mut self) -> Vec<ModError> {
        if self.base_systems.is_none() {
            return Vec::new();
        }
        let missing = self.order.iter().find_map(|key| {
            let loaded = self.loaded.get(*key)?;
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                return None;
            }
            let ruleset = manifest_in(&self.catalog, &loaded.id)?.ruleset.as_ref()?;
            Some((*key, loaded.id.clone(), ruleset.id.clone(), self.ruleset_selection(ruleset, None)?))
        });
        let Some((key, package, ruleset, refused)) = missing else { return Vec::new() };
        let problems_before = self.problems.len();
        let message = format!("its ruleset {ruleset} is paused: {refused}");
        let mut down = BTreeMap::new();
        self.park_state(key);
        self.refuse_bound(key, refused, &mut down);
        self.refuse_needing(&mut down, true);
        self.refresh_subscribed();
        let mut diagnostics = vec![ModError::Live { id: package, message }];
        diagnostics.extend(self.problems.drain(problems_before..));
        diagnostics
    }

    /// The running ruleset packages that pin a slot to `provider` while it owns that slot, each with the refusal it
    /// would get once `provider` is gone (no mod owns the slot then). Disabling `provider` live parks them with it
    /// (they need it); the caller tells why.
    pub(crate) fn rulesets_pinning(&self, provider: &ModId) -> Vec<(ModId, String, Refused)> {
        let taken = self.taken_systems(None);
        self.order
            .iter()
            .filter_map(|key| {
                let loaded = self.loaded.get(*key)?;
                if !matches!(loaded.status, ModStatus::Loaded(_)) {
                    return None;
                }
                let ruleset = manifest_in(&self.catalog, &loaded.id)?.ruleset.as_ref()?;
                let (slot, wanted) = ruleset
                    .providers
                    .iter()
                    .find(|(slot, wanted)| *wanted == provider && taken.get(*slot) == Some(provider))?;
                let refused =
                    Refused::RulesetProviderMissing { slot: slot.clone(), wanted: wanted.clone(), bound: None };
                Some((loaded.id.clone(), ruleset.id.clone(), refused))
            })
            .collect()
    }

    /// The ruleset packages paused for a missing provider ([`Refused::RulesetProviderMissing`]) whose pinned slots
    /// are all owned by the mods they name again, in load order: a live enable brings each back.
    pub(crate) fn paused_rulesets_ready(&self) -> Vec<ModId> {
        self.order
            .iter()
            .filter_map(|key| {
                let loaded = self.loaded.get(*key)?;
                if !matches!(loaded.status, ModStatus::Refused(Refused::RulesetProviderMissing { .. })) {
                    return None;
                }
                let ruleset = manifest_in(&self.catalog, &loaded.id)?.ruleset.as_ref()?;
                self.ruleset_selection(ruleset, Some(*key)).is_none().then(|| loaded.id.clone())
            })
            .collect()
    }

    /// Why `ruleset` cannot run with the systems bound now (those of `except` left out): the first slot it pins, in
    /// slot order, that the mod it names does not own.
    fn ruleset_selection(&self, ruleset: &Ruleset, except: Option<ModKey>) -> Option<Refused> {
        let taken = self.taken_systems(except);
        ruleset.providers.iter().find_map(|(slot, wanted)| {
            let bound = taken.get(slot);
            (bound != Some(wanted)).then(|| Refused::RulesetProviderMissing {
                slot: slot.clone(),
                wanted: wanted.clone(),
                bound: bound.cloned(),
            })
        })
    }

    /// Refuses the bound mod `key` for `refused`: it listens to nothing, owns no system, part or share, and `down`
    /// names it.
    fn refuse_bound(&mut self, key: ModKey, refused: Refused, down: &mut BTreeMap<ModId, String>) {
        let Some(loaded) = self.loaded.get_mut(key) else { return };
        down.insert(loaded.id.clone(), refused.to_string());
        loaded.status = ModStatus::Refused(refused);
        loaded.registration.subscribed = HookSet::default();
        loaded.owned_systems.clear();
        loaded.stepped_systems.clear();
        self.systems.retain(|system| system.owner != key);
        self.parts.drop_owner(key);
        self.session.budget.release(key);
    }

    /// The ruleset of the session: the running mod whose manifest has a `[ruleset]` (binding leaves at most one).
    #[must_use]
    pub fn active_ruleset(&self) -> Option<(&ModId, &Ruleset)> {
        self.order.iter().find_map(|key| {
            let loaded = self.loaded.get(*key)?;
            let ruleset = manifest_in(&self.catalog, &loaded.id)?.ruleset.as_ref()?;
            matches!(loaded.status, ModStatus::Loaded(_)).then_some((&loaded.id, ruleset))
        })
    }

    /// The mod that took over the game system `slot` (`<slot>@<major>`); `None` while the game runs its own.
    #[must_use]
    pub fn system_owner(&self, slot: &str) -> Option<&ModId> {
        self.systems
            .iter()
            .find(|system| system.replaced && system.claim.as_deref() == Some(slot))
            .and_then(|system| self.loaded.get(system.owner))
            .map(|owner| &owner.id)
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
        if let Some(ruleset) = &manifest.ruleset
            && let Some(refused) = self.live_ruleset_conflict(ruleset, replacing)
        {
            return Some(Err(refused));
        }
        Some(bind_wanted(&claimant, &taken, &used_ids, base))
    }

    /// Why a ruleset package enabled live (in place of `replacing`) cannot run: another running mod has a ruleset, or
    /// a slot it pins is not owned by the mod it names.
    fn live_ruleset_conflict(&self, ruleset: &Ruleset, replacing: Option<ModKey>) -> Option<Refused> {
        let running = self.order.iter().filter(|key| Some(**key) != replacing).find_map(|key| {
            let loaded = self.loaded.get(*key)?;
            let has = manifest_in(&self.catalog, &loaded.id).is_some_and(|manifest| manifest.ruleset.is_some());
            (has && loaded.is_active()).then(|| loaded.id.clone())
        });
        if let Some(other) = running {
            return Some(Refused::RulesetConflict { ruleset: ruleset.id.clone(), with: vec![other] });
        }
        self.ruleset_selection(ruleset, replacing)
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

#[cfg(test)]
mod ruleset_live_tests {
    //! A running ruleset whose pinned provider loses its slot live (unloaded, or reloaded into code that no longer
    //! takes the slot over) pauses with [`Refused::RulesetProviderMissing`] and a diagnostic, and comes back once
    //! the provider owns the slot again.

    use std::cell::Cell;
    use std::path::Path;

    use avenue_mod_api::{API, CellXZ, Date, Hooks, Money, NativeMod, ObjRef, Registrar, SystemSpec, ZoneType};

    use super::super::attachments::HolderTag;
    use super::super::limits::{Timing, run_inline};
    use super::super::mods::{LoadOptions, Mods};
    use super::*;
    use crate::choices::{ChoiceStore, Choices};
    use crate::discovery::Linked;
    use crate::paths::ModPaths;
    use crate::world::WorldView;

    const SLOT: &str = "traffic.routes@1";

    thread_local! {
        /// Whether the router's code takes the route slot over; a reload reads it again.
        static CLAIMS: Cell<bool> = const { Cell::new(true) };
    }

    #[derive(Default)]
    struct Router;

    impl Hooks for Router {
        fn register(&self, r: &mut dyn Registrar) {
            if CLAIMS.get() {
                r.system(SystemSpec { name: "router", replaces: Some(SLOT) });
            }
        }
    }

    #[derive(Default)]
    struct Plain;

    impl Hooks for Plain {
        fn register(&self, _r: &mut dyn Registrar) {}
    }

    const ROUTER: &str = "id = \"router\"\nname = \"router\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
        capabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \"router\"\nreplaces = \"traffic.routes@1\"\n\
        [native]\nbuild = \"test\"\n";
    const SCEN: &str = "id = \"scen\"\nname = \"scen\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
        capabilities = []\n[dependencies]\nrouter = \"*\"\n[ruleset]\nid = \"island\"\nversion = 1\n\
        providers = { \"traffic.routes@1\" = \"router\" }\n[native]\nbuild = \"test\"\n";
    const ADDON: &str = "id = \"addon\"\nname = \"addon\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
        capabilities = []\n[dependencies]\nscen = \"*\"\n[native]\nbuild = \"test\"\n";

    struct World;

    impl WorldView for World {
        fn date(&self) -> Date {
            Date::default()
        }
        fn funds(&self) -> Money {
            Money(0)
        }
        fn residential_population(&self) -> u32 {
            0
        }
        fn city_cells(&self) -> (u32, u32) {
            (64, 64)
        }
        fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
            None
        }
        fn saved_id(&self, object: ObjRef) -> Option<u64> {
            Some(object.raw())
        }
    }

    /// The router, the ruleset package pinning the route slot to it and a mod needing the package, all on, bound
    /// against the route slot with a city open; the package holds a record of the city.
    fn start(dir: &Path) -> Mods {
        CLAIMS.set(true);
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        for id in ["router", "scen", "addon"] {
            choices.set_enabled(ModId::new(id).expect("a valid id"), true);
            choices.set_trusted(format!("{id}@1.0.0"), true);
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let router = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Router) } };
        let plain = || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Plain) } };
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![
                Linked { locales: &[], manifest: ROUTER, entry: router },
                Linked { locales: &[], manifest: SCEN, entry: plain },
                Linked { locales: &[], manifest: ADDON, entry: plain },
            ],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        mods.bind_systems(&[BaseSystem { id: SystemId(100), name: SLOT }]);
        mods.city_opened(Vec::new());
        let key = mods.key_of("scen").expect("loaded");
        let scen = mods.loaded.get_mut(key).expect("loaded");
        scen.store.set("calendar", HolderTag::City, 0, b"month 3".to_vec()).expect("within the caps");
        assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some("scen"));
        mods
    }

    fn status(mods: &Mods, id: &str) -> ModStatus {
        mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("a row").status
    }

    fn calendar(mods: &Mods) -> Option<Vec<u8>> {
        let loaded = mods.loaded.get(mods.key_of("scen")?)?;
        loaded.store.get("calendar", HolderTag::City, 0).map(<[u8]>::to_vec)
    }

    fn missing() -> Refused {
        Refused::RulesetProviderMissing {
            slot: SLOT.to_owned(),
            wanted: ModId::new("router").expect("a valid id"),
            bound: None,
        }
    }

    /// The diagnostic the paused package got.
    fn diagnostic(mods: &Mods) -> String {
        let line = mods.problems().iter().map(ToString::to_string).find(|line| line.starts_with("scen:"));
        line.expect("the paused ruleset is told")
    }

    /// Behaviour: the router reloaded into code that no longer takes the route slot over leaves the ruleset paused:
    /// the package is refused with `RulesetProviderMissing` naming the slot and the router, the mod needing it is
    /// refused with it, a diagnostic names the ruleset, and the package's state of the city is kept. Reloading the
    /// router into code that takes the slot over again brings the ruleset back with its state. Why: a ruleset must
    /// never run against the game's own algorithm (or another provider) for a slot it pins.
    #[test]
    fn a_provider_reloaded_without_its_slot_pauses_the_ruleset() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = start(dir.path());

        CLAIMS.set(false);
        let entry = mods.catalog.mods.iter_mut().find(|available| available.manifest.id.as_str() == "router");
        entry.expect("listed").manifest.providers.clear();
        mods.reload_live_in(&World, "router", &mut Vec::new()).expect("reloaded");
        assert_eq!(mods.system_owner(SLOT), None);
        assert_eq!(status(&mods, "scen"), ModStatus::Refused(missing()));
        assert!(mods.active_ruleset().is_none());
        assert!(matches!(status(&mods, "addon"), ModStatus::Refused(Refused::DependencyRefused { .. })));
        let line = diagnostic(&mods);
        assert!(line.contains("island") && line.contains("paused") && line.contains(&missing().to_string()), "{line}");
        let parked = mods.parked.get(&ModId::new("scen").expect("a valid id")).expect("the state is parked");
        assert_eq!(parked.store.get("calendar", HolderTag::City, 0), Some(&b"month 3"[..]));

        CLAIMS.set(true);
        let provider = Provider { name: "router".to_owned(), replaces: SLOT.to_owned() };
        let entry = mods.catalog.mods.iter_mut().find(|available| available.manifest.id.as_str() == "router");
        entry.expect("listed").manifest.providers.push(provider);
        mods.reload_live_in(&World, "router", &mut Vec::new()).expect("reloaded");
        assert_eq!(mods.active_ruleset().map(|(owner, _)| owner.as_str()), Some("scen"));
        assert_eq!(calendar(&mods).as_deref(), Some(&b"month 3"[..]), "the state came back");
    }

    /// Behaviour: unloading the router while the ruleset runs pauses the ruleset with `RulesetProviderMissing`.
    /// Why: every path that takes the slot from the pinned provider is re-checked, not only a live disable.
    #[test]
    fn unloading_the_provider_pauses_the_ruleset() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = start(dir.path());
        let key = mods.key_of("router").expect("loaded");
        assert!(mods.unload(key, &World, &mut Vec::new()).is_some());
        assert_eq!(status(&mods, "scen"), ModStatus::Refused(missing()));
        assert!(mods.active_ruleset().is_none());
    }
}
