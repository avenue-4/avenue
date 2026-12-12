//! Object behaviour: what the game's object sites (`crate::site_objects`) hand the mods. One committed change of a
//! lot, building, network piece or vehicle reaches, in order, the native Parts of its kind and type
//! (`runtime/parts.rs`), then every object handler (`Registrar::object_handler`, declaration 7) that selects its kind,
//! type and change, once per handler, as an `ObjectChanged` record (hook 78). A batching guest gets its records
//! gathered and delivered together at the next flush, like the other batchable notices.
//!
//! The handlers live in each load's `Registration`, so a disable, reload or failure takes them away with the load and
//! the registry is never rebuilt by hand. The identities ([`ObjectState`]) are the host's: an [`ObjectKey`] is given
//! only while a Part or handler listens to the kind, so a game without object mods allocates nothing. A change that
//! names an object the host has no key for (an update or removal after the object was removed, or of an object made
//! while nobody listened) is a late event: it is dropped and counted.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use avenue_mod_api::{
    BuildingTypeId, CellXZ, ChangeKind, Hook, LotConfigId, NetworkType, ObjRef, ObjectChangeEvent, ObjectKey,
    ObjectKind, VehicleId, VehicleType, Wire,
};

use super::batch::BATCH_BYTES;
use super::mods::{Instance, LoadedMod, Mods};
use super::object_ids::ObjectIds;
use super::slots::ModKey;
use super::{call_sim, flush_mod, may_call};
use crate::id::ModId;
use crate::manifest::Capability;
use crate::world::{HolderKind, Order, WorldView};

/// One committed change of one object, as a game site reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectChange {
    pub kind: ObjectKind,
    pub change: ChangeKind,
    /// The object the saved id belongs to: the lot, for a lot and for the building on it; the object itself for a
    /// network piece or a vehicle.
    pub holder: ObjRef,
    /// The object's own handle in this run.
    pub live: ObjRef,
    /// The lot configuration, building type, network type or vehicle type.
    pub type_id: u32,
    /// The anchor cell: a lot's first cell, a network piece's cell.
    pub cell: CellXZ,
}

/// The identities of the open city's objects, and what was dropped as late.
#[derive(Default)]
pub(crate) struct ObjectState {
    /// Shared, and only ever reset in place, so the game's `WorldView::saved_id` can still answer while a mod call
    /// has the session (`crate::site_objects` lends it for the length of the call).
    ids: Arc<Mutex<ObjectIds>>,
    /// The spawn number of each live vehicle (vehicles are never saved).
    vehicles: BTreeMap<u64, u32>,
    spawns: u32,
    /// Changes dropped because they named an object with no key.
    pub stale: u64,
}

/// The key of a network piece: its cell, packed (stable across saves), generation 0.
fn network_key(cell: CellXZ) -> ObjectKey {
    let x = u64::from(u32::from_ne_bytes(cell.x.to_ne_bytes()));
    let z = u64::from(u32::from_ne_bytes(cell.z.to_ne_bytes()));
    ObjectKey { saved: (z << 32) | x, generation: 0 }
}

impl ObjectState {
    /// The identities, for one statement: never held across a mod call.
    pub(crate) fn ids(&self) -> MutexGuard<'_, ObjectIds> {
        self.ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The shared identities, for `crate::site_objects` to lend.
    pub(crate) fn shared_ids(&self) -> &Arc<Mutex<ObjectIds>> {
        &self.ids
    }

    /// No identity, vehicle or late change is left (a city closed or opened); the shared table stays the same one.
    pub(crate) fn reset(&mut self, ids: ObjectIds) {
        *self.ids() = ids;
        self.vehicles.clear();
        self.spawns = 0;
        self.stale = 0;
    }

    /// `change` as the mods get it: a lot reported removed without a type (a demolished lot loses its configuration
    /// before the game deletes it) is removed as the type its key was given with.
    fn typed(&self, change: &ObjectChange) -> ObjectChange {
        let mut change = *change;
        if change.kind == ObjectKind::Lot && change.change == ChangeKind::Removed && change.type_id == 0 {
            change.type_id = self.ids().type_of(change.holder).unwrap_or(0);
        }
        change
    }

    /// The key `change` names, given or taken as the change says; `None` for a late event.
    fn key_of(&mut self, change: &ObjectChange) -> Option<ObjectKey> {
        let ObjectChange { kind, change, holder, live, type_id, cell } = *change;
        match (kind, change) {
            (ObjectKind::Lot, ChangeKind::Created) => Some(self.ids().created(holder, cell, type_id)),
            (ObjectKind::Lot, ChangeKind::Removed) => self.ids().removed(holder),
            (ObjectKind::Lot | ObjectKind::Building, ChangeKind::Updated) | (ObjectKind::Lot, ChangeKind::Restored) => {
                self.ids().get(holder)
            }
            (ObjectKind::Building, ChangeKind::Created | ChangeKind::Restored) => {
                let mut ids = self.ids();
                let key = ids.get(holder)?;
                ids.alias(live, key);
                Some(key)
            }
            (ObjectKind::Building, ChangeKind::Removed) => {
                let mut ids = self.ids();
                ids.unalias(live).or_else(|| ids.get(holder))
            }
            (ObjectKind::Network, _) => Some(network_key(cell)),
            (ObjectKind::Vehicle, ChangeKind::Created) => {
                self.spawns = self.spawns.wrapping_add(1);
                self.vehicles.insert(live.raw(), self.spawns);
                Some(ObjectKey { saved: 0, generation: self.spawns })
            }
            (ObjectKind::Vehicle, ChangeKind::Removed) => {
                self.vehicles.remove(&live.raw()).map(|generation| ObjectKey { saved: 0, generation })
            }
            (ObjectKind::Vehicle, _) => {
                self.vehicles.get(&live.raw()).map(|&generation| ObjectKey { saved: 0, generation })
            }
        }
    }
}

/// Whether `spec` selects a change of `kind`, type `type_id`, `change`.
fn selects(spec: &avenue_mod_api::registrar::ObjectHandlerSpec, change: &ObjectChange) -> bool {
    spec.kind == change.kind
        && spec.type_filter.is_none_or(|type_id| type_id == change.type_id)
        && spec.events & change.change.bit() != 0
}

/// Whether `loaded` takes object records of `kind` at all: subscribed (it has the capability) and, for vehicles,
/// allowed traffic.
fn listens(loaded: &LoadedMod, kind: ObjectKind) -> bool {
    loaded.is_active()
        && loaded.registration.subscribed.contains(Hook::ObjectChanged)
        && (kind != ObjectKind::Vehicle || loaded.allows(Capability::Traffic))
        && loaded.registration.object_handlers.iter().any(|spec| spec.kind == kind)
}

/// Drops the object handlers `loaded` may not have, each with the reason: all of them when the mod lost its
/// `ObjectChanged` subscription (no `sim-read`; that refusal is already reported), a vehicle handler without
/// `traffic`. A mod whose every handler was refused is no longer subscribed.
pub(crate) fn refuse_handlers(loaded: &mut LoadedMod) -> Vec<String> {
    let mut refused = Vec::new();
    if !loaded.registration.subscribed.contains(Hook::ObjectChanged) {
        loaded.registration.object_handlers.clear();
        return refused;
    }
    let traffic = loaded.allows(Capability::Traffic);
    let had = !loaded.registration.object_handlers.is_empty();
    loaded.registration.object_handlers.retain(|spec| {
        let allowed = spec.kind != ObjectKind::Vehicle || traffic;
        if !allowed {
            refused.push(format!(
                "the vehicle object handler {} needs the capability \"{}\"",
                spec.handler,
                Capability::Traffic
            ));
        }
        allowed
    });
    if had && loaded.registration.object_handlers.is_empty() {
        loaded.registration.subscribed.remove(Hook::ObjectChanged);
    }
    refused
}

impl Mods {
    /// Whether a running mod listens to objects of `kind` (a Part or an object handler): the game tests this before
    /// it builds a change. A lot is also followed while buildings are, since a building shares its lot's key.
    #[must_use]
    pub fn wants_objects(&self, kind: ObjectKind) -> bool {
        let listening = |kind: ObjectKind| {
            self.parts.has_kind(kind)
                || self
                    .site_index
                    .hook(Hook::ObjectChanged)
                    .iter()
                    .filter_map(|&key| self.loaded.get(key))
                    .any(|loaded| listens(loaded, kind))
        };
        listening(kind) || (kind == ObjectKind::Lot && listening(ObjectKind::Building))
    }

    /// One committed change, in the order the game made them: the native Parts of the kind and type, then every
    /// handler that selects it, once each (gathered for a batching guest). A removed lot or building also takes
    /// every mod's records held on it. Nothing happens, and no key is given, when nobody listens to the kind.
    pub fn object_changed(&mut self, world: &dyn WorldView, change: &ObjectChange, out: &mut Vec<Order>) {
        if !self.wants_objects(change.kind) {
            return;
        }
        let change = &self.parts.objects.typed(change);
        let Some(key) = self.parts.objects.key_of(change) else {
            self.parts.objects.stale += 1;
            return;
        };
        self.call_parts(world, change, out);
        self.deliver_object(world, change, key, None, out);
        if change.change == ChangeKind::Removed {
            match change.kind {
                ObjectKind::Lot => self.object_removed(HolderKind::Lot, key.saved),
                ObjectKind::Building => self.object_removed(HolderKind::Occupant, key.saved),
                ObjectKind::Network | ObjectKind::Vehicle => {}
            }
        }
    }

    /// The restore pass: each live object gets a `Restored` record, and each object of the open city's saved
    /// identities that is no longer there a `Removed` one (its records held by mods are dropped too). With `only`,
    /// for a mod enabled or reloaded live: the live objects for that mod alone, against the identities as they are.
    /// Without, after a city opened: the saved identities are first matched to the live lots.
    pub fn objects_restored(
        &mut self,
        world: &dyn WorldView,
        live: &[ObjectChange],
        only: Option<&ModId>,
        out: &mut Vec<Order>,
    ) {
        let only = match only {
            Some(id) => match self.key_of(id.as_str()) {
                Some(key) => Some(key),
                None => return,
            },
            None => None,
        };
        self.restore_objects(world, live, only, out);
    }

    /// The restore pass for the load `key`, just enabled or reloaded live: the engine's walk of the live objects
    /// (`crate::site_objects::set_object_walk`), each restored to that mod alone. A mod with no object handler costs
    /// no walk.
    pub(crate) fn objects_restored_live(&mut self, world: &dyn WorldView, key: ModKey, out: &mut Vec<Order>) {
        if self.loaded.get(key).is_none_or(|loaded| loaded.registration.object_handlers.is_empty()) {
            return;
        }
        let live = crate::site_objects::walk_objects(&self.parts.objects);
        if !live.is_empty() {
            self.restore_objects(world, &live, Some(key), out);
        }
    }

    fn restore_objects(
        &mut self,
        world: &dyn WorldView,
        live: &[ObjectChange],
        only: Option<ModKey>,
        out: &mut Vec<Order>,
    ) {
        if !ObjectKind::ALL.into_iter().any(|kind| self.wants_objects(kind)) {
            return;
        }
        let mut gone = Vec::new();
        if only.is_none() {
            let lots: Vec<(ObjRef, CellXZ, u32)> = live
                .iter()
                .filter(|change| change.kind == ObjectKind::Lot)
                .map(|change| (change.holder, change.cell, change.type_id))
                .collect();
            gone = self.parts.objects.ids().rebind(&lots).1;
        }
        for change in live {
            let restored = ObjectChange { change: ChangeKind::Restored, ..*change };
            let key = match restored.kind {
                // A lot nobody followed before (a mod enabled live) is given its key now.
                ObjectKind::Lot => {
                    Some(self.parts.objects.ids().created(restored.holder, restored.cell, restored.type_id))
                }
                _ => self.parts.objects.key_of(&restored),
            };
            match key {
                Some(key) => self.deliver_object(world, &restored, key, only, out),
                None => self.parts.objects.stale += 1,
            }
        }
        for (key, cell, type_id) in gone {
            let removed = ObjectChange {
                kind: ObjectKind::Lot,
                change: ChangeKind::Removed,
                holder: ObjRef::from_raw(0),
                live: ObjRef::from_raw(0),
                type_id,
                cell,
            };
            self.deliver_object(world, &removed, key, None, out);
            self.object_removed(HolderKind::Lot, key.saved);
        }
    }

    /// The saved id of the live object `object` (a lot, or the building on it), for `WorldView::saved_id`.
    #[must_use]
    pub fn saved_object_id(&self, object: ObjRef) -> Option<u64> {
        self.parts.objects.ids().get(object).map(|key| key.saved)
    }

    /// The open city's identities as the host record `avenue.object_ids` saves them; `None` while none was given,
    /// so a city no object mod ever saw saves nothing.
    #[must_use]
    pub fn object_ids_record(&self) -> Option<Vec<u8>> {
        let ids = self.parts.objects.ids();
        (!ids.is_empty()).then(|| ids.encode())
    }

    /// A city opened: its saved identities (`None` for a city that has none), to be matched to the live lots by
    /// the restore pass. Bytes that do not decode leave no identity, and say why.
    pub fn open_object_ids(&mut self, record: Option<&[u8]>) -> Result<(), String> {
        self.parts.objects.reset(ObjectIds::default());
        let Some(bytes) = record else { return Ok(()) };
        let ids = ObjectIds::decode(bytes).map_err(|error| error.to_string())?;
        self.parts.objects.reset(ids);
        Ok(())
    }

    /// The identities and what goes with them, for `crate::site_objects`.
    pub(crate) fn object_state(&self) -> &ObjectState {
        &self.parts.objects
    }

    /// The changes dropped as late since the city opened: they named an object with no key.
    #[must_use]
    pub fn stale_object_events(&self) -> u64 {
        self.parts.objects.stale
    }

    /// How many object handlers the running load of `id` has.
    #[must_use]
    pub fn object_handler_count(&self, id: &str) -> usize {
        self.key_of(id)
            .and_then(|key| self.loaded.get(key))
            .map_or(0, |loaded| loaded.registration.object_handlers.len())
    }

    /// The native Parts of the change's kind and type.
    fn call_parts(&mut self, world: &dyn WorldView, change: &ObjectChange, out: &mut Vec<Order>) {
        let (type_id, live) = (change.type_id, change.live);
        match (change.kind, change.change) {
            (ObjectKind::Lot, ChangeKind::Created) => self.lot_placed(world, LotConfigId(type_id), live, out),
            (ObjectKind::Lot, ChangeKind::Removed) => self.lot_removed(world, LotConfigId(type_id), live, out),
            (ObjectKind::Building, ChangeKind::Created) => {
                self.building_built(world, BuildingTypeId(type_id), live, out);
            }
            (ObjectKind::Building, ChangeKind::Removed) => {
                self.building_demolished(world, BuildingTypeId(type_id), live, out);
            }
            (ObjectKind::Network, ChangeKind::Created | ChangeKind::Updated | ChangeKind::Removed) => {
                self.network_changed(world, NetworkType(type_id), change.cell, out);
            }
            (ObjectKind::Vehicle, ChangeKind::Created) => {
                self.vehicle_spawned(world, VehicleType(type_id), VehicleId(live.raw()), out);
            }
            (ObjectKind::Vehicle, ChangeKind::Removed) => {
                self.vehicle_despawned(world, VehicleType(type_id), VehicleId(live.raw()), out);
            }
            _ => {}
        }
    }

    /// One record per handler that selects `change`, to every listening mod in load order (or `only`).
    fn deliver_object(
        &mut self,
        world: &dyn WorldView,
        change: &ObjectChange,
        key: ObjectKey,
        only: Option<ModKey>,
        out: &mut Vec<Order>,
    ) {
        let hook = Hook::ObjectChanged;
        let mut event = ObjectChangeEvent {
            handler: 0,
            kind: change.kind as u8,
            change: change.change as u8,
            key,
            type_id: change.type_id,
            cell: change.cell,
            live: change.live,
        };
        let mut record = Vec::new();
        for &mod_key in self.site_index.hook(hook) {
            if only.is_some_and(|only| only != mod_key) {
                continue;
            }
            let Some(loaded) = self.loaded.get_mut(mod_key) else { continue };
            self.session.counters.visited += 1;
            if !listens(loaded, change.kind) {
                continue;
            }
            for at in 0..loaded.registration.object_handlers.len() {
                let Some(loaded) = self.loaded.get_mut(mod_key) else { break };
                let Some(spec) = loaded.registration.object_handlers.get(at).copied() else { break };
                if !selects(&spec, change) {
                    continue;
                }
                event.handler = spec.handler;
                record.clear();
                event.encode(&mut record);
                if loaded.gathers(hook) {
                    if loaded.is_active() {
                        // A batch always fits the guest's inbox: a full one leaves before the next record joins.
                        if self.session.mailbox.bytes_of(mod_key) >= BATCH_BYTES {
                            flush_mod(&mut self.session, mod_key, loaded, world, out);
                        }
                        self.session.mailbox.push(mod_key, hook, &record);
                    }
                    continue;
                }
                if !may_call(&self.session, loaded, Some(hook)) {
                    continue;
                }
                let input: &[u8] = if matches!(loaded.instance, Instance::Wasm { .. }) { &record } else { &[] };
                call_sim(
                    &mut self.session,
                    mod_key,
                    loaded,
                    world,
                    Some(Hook::ObjectChanged),
                    input,
                    out,
                    |hooks, host| hooks.object_changed(host, &mut event),
                    |_| (),
                );
            }
        }
        self.refresh_if_dirty();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use avenue_mod_api::registrar::ObjectHandlerSpec;
    use avenue_mod_api::{Date, Hooks, Money, Registrar, SimHost, TickEvent, ZoneType, object_events};

    use super::*;
    use crate::runtime::registration::Registration;
    use crate::runtime::state::RunState;
    use crate::screen::ModStatus;

    struct City;

    impl WorldView for City {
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
        fn saved_id(&self, _object: ObjRef) -> Option<u64> {
            None
        }
    }

    /// A native mod that writes down each object record as `<handler>:<live>`.
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Hooks for Recorder {
        fn register(&self, _r: &mut dyn Registrar) {}
        fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
            self.0.lock().expect("the journal").push(format!("{}:{}", e.handler, e.live.raw()));
        }
    }

    /// A running mod with two lot handlers (1: every lot, 2: lots of type 5), batching as a v2 guest would.
    fn batching_recorder() -> (Mods, ModKey, Arc<Mutex<Vec<String>>>) {
        let journal = Arc::new(Mutex::new(Vec::new()));
        let mut registration = Registration::default();
        let all = object_events::ALL;
        registration.add_object_handler(ObjectHandlerSpec {
            handler: 1,
            kind: ObjectKind::Lot,
            type_filter: None,
            events: all,
        });
        registration.add_object_handler(ObjectHandlerSpec {
            handler: 2,
            kind: ObjectKind::Lot,
            type_filter: Some(5),
            events: all,
        });
        let mut loaded = LoadedMod::new(
            ModId::new("recorder").expect("a valid id"),
            Instance::Native(Arc::new(Recorder(Arc::clone(&journal)))),
            registration,
            ModStatus::Loaded(RunState::Running),
            None,
        );
        loaded.batching = true;
        loaded.capabilities.insert(Capability::SimRead);
        let mut mods = Mods::none();
        let key = mods.push_loaded(loaded);
        mods.refresh_subscribed();
        (mods, key, journal)
    }

    fn lot(live: u64, type_id: u32) -> ObjectChange {
        ObjectChange {
            kind: ObjectKind::Lot,
            change: ChangeKind::Created,
            holder: ObjRef::from_raw(live),
            live: ObjRef::from_raw(live),
            type_id,
            cell: CellXZ { x: i32::try_from(live).expect("small"), z: 0 },
        }
    }

    /// Behaviour: a batching mod gets nothing at the time; at the next tick it gets every record once, in the order
    /// the changes happened and, within one change, its handlers in declaration order, in one charged call.
    #[test]
    fn a_batching_mod_gets_its_records_once_per_flush_in_order() {
        let (mut mods, key, journal) = batching_recorder();
        let mut out = Vec::new();
        for (live, type_id) in [(10, 5), (11, 6), (12, 5)] {
            mods.object_changed(&City, &lot(live, type_id), &mut out);
        }
        assert!(journal.lock().expect("the journal").is_empty(), "nothing before the flush");
        mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
        assert_eq!(*journal.lock().expect("the journal"), ["1:10", "2:10", "1:11", "1:12", "2:12"]);
        assert_eq!(mods.loaded.get(key).expect("the mod").stats.calls, 1, "one call for the whole batch");
        mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
        assert_eq!(journal.lock().expect("the journal").len(), 5, "delivered once");
    }
}
