//! Notices gathered per tick. A wasm guest that asks for batched notices (`ABI_FLAG_BATCHED_NOTICES`) gets the
//! batchable notices of a tick in one call instead of one call per event: a sequence of [`BatchHeader`]s, each
//! followed by `count` records of that hook's event in the `Wire` layout, in the order the events happened.
//!
//! Which hooks gather is [`delivery`]: the frequent world and traffic notices are [`Delivery::Batched`], and
//! `TrafficNetwork`, a full picture of the network, is [`Delivery::Latest`] (only the last one of a flush is kept).
//! Every other hook is [`Delivery::Immediate`]: no answer is ever deferred. A mod's pending notices are delivered
//! (flushed) before any immediate call to the same mod, at the start of each tick, before a lifecycle hook and when
//! the frame asks for it while the sim is paused, so a mod never sees its events out of order.

use avenue_mod_api::abi::BatchHeader;
use avenue_mod_api::{Hook, Wire};

use super::slots::ModKey;

/// How a notice reaches a mod that takes batched notices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Delivery {
    /// One call per event, at once.
    Immediate,
    /// Gathered and delivered together, every event in order.
    Batched,
    /// Gathered; only the last event of a flush is delivered.
    Latest,
}

/// How `hook`'s events reach a mod that takes batched notices.
#[must_use]
pub(crate) const fn delivery(hook: Hook) -> Delivery {
    match hook {
        Hook::VehicleDespawn
        | Hook::CommuteTrip
        | Hook::LotDeveloped
        | Hook::LotAbandoned
        | Hook::LotDemolished
        | Hook::ZoneChanged
        | Hook::NetworkChanged
        | Hook::BuildingPlaced
        | Hook::ObjectChanged => Delivery::Batched,
        Hook::TrafficNetwork => Delivery::Latest,
        _ => Delivery::Immediate,
    }
}

/// The most bytes of records one mod may have waiting: a batch always fits a v2 guest's inbox, so it is one
/// crossing. A mod past it is flushed before the next event is added.
pub(crate) const BATCH_BYTES: usize = avenue_mod_api::abi::INBOX_BYTES as usize - 4 * BatchHeader::BYTES;

/// One gathered event: its hook and where its record is in the mod's arena.
struct Entry {
    hook: Hook,
    start: usize,
    end: usize,
    /// False once a later event of a [`Delivery::Latest`] hook replaced it.
    live: bool,
}

/// What one mod has waiting, in the order it happened.
pub(crate) struct Gathered {
    key: ModKey,
    entries: Vec<Entry>,
    arena: Vec<u8>,
}

impl Gathered {
    fn live(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| entry.live)
    }

    fn live_bytes(&self) -> usize {
        self.live().map(|entry| entry.end - entry.start).sum()
    }

    /// Every record still to deliver, with its hook, in the order the events happened.
    pub(crate) fn records(&self) -> impl Iterator<Item = (Hook, &[u8])> {
        self.live().map(|entry| (entry.hook, &self.arena[entry.start..entry.end]))
    }

    /// The hook of the first record: what the delivery is checked and charged as.
    pub(crate) fn first_hook(&self) -> Option<Hook> {
        self.live().next().map(|entry| entry.hook)
    }

    /// Writes the records into `batch` (cleared first) as a batch; the number of records. Consecutive events of one
    /// hook share a header.
    pub(crate) fn write_batch(&self, batch: &mut Vec<u8>) -> u32 {
        batch.clear();
        let entries = &self.entries;
        let mut records = 0u32;
        let mut at = 0;
        while at < entries.len() {
            if !entries[at].live {
                at += 1;
                continue;
            }
            let hook = entries[at].hook;
            let mut end = at;
            let mut count = 0u32;
            // A replaced record between two of the same hook does not split their run.
            while end < entries.len() && (!entries[end].live || entries[end].hook == hook) {
                count += u32::from(entries[end].live);
                end += 1;
            }
            BatchHeader { hook: hook.wire_id(), count }.encode(batch);
            for entry in entries[at..end].iter().filter(|entry| entry.live) {
                batch.extend_from_slice(&self.arena[entry.start..entry.end]);
            }
            records = records.saturating_add(count);
            at = end;
        }
        records
    }
}

/// The notices each mod has waiting. Emptied buffers are kept for reuse, so a steady game gathers without
/// allocating.
#[derive(Default)]
pub(crate) struct Mailbox {
    pending: Vec<Gathered>,
    spare: Vec<Gathered>,
}

impl Mailbox {
    /// Whether no mod has anything waiting: the one test every call pays.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// The loads that have records waiting.
    pub(crate) fn keys(&self) -> impl Iterator<Item = ModKey> + '_ {
        self.pending.iter().map(|pending| pending.key)
    }

    /// The bytes of records `key` has waiting.
    pub(crate) fn bytes_of(&self, key: ModKey) -> usize {
        self.pending.iter().find(|pending| pending.key == key).map_or(0, Gathered::live_bytes)
    }

    /// Adds `record`, one event of `hook` in the wire layout, to what `key` has waiting. A [`Delivery::Latest`]
    /// hook's earlier event is dropped.
    pub(crate) fn push(&mut self, key: ModKey, hook: Hook, record: &[u8]) {
        let at = match self.pending.iter().position(|pending| pending.key == key) {
            Some(at) => at,
            None => {
                let mut fresh =
                    self.spare.pop().unwrap_or_else(|| Gathered { key, entries: Vec::new(), arena: Vec::new() });
                fresh.key = key;
                self.pending.push(fresh);
                self.pending.len() - 1
            }
        };
        let pending = &mut self.pending[at];
        if delivery(hook) == Delivery::Latest {
            for entry in pending.entries.iter_mut().filter(|entry| entry.hook == hook) {
                entry.live = false;
            }
            // A replaced record at the end of the arena gives its bytes back at once.
            while let Some(entry) = pending.entries.pop_if(|entry| !entry.live) {
                pending.arena.truncate(entry.start);
            }
        }
        let start = pending.arena.len();
        pending.arena.extend_from_slice(record);
        pending.entries.push(Entry { hook, start, end: pending.arena.len(), live: true });
    }

    /// What `key` has waiting, taken out; give it back with [`Mailbox::recycle`] once delivered.
    pub(crate) fn take(&mut self, key: ModKey) -> Option<Gathered> {
        let at = self.pending.iter().position(|pending| pending.key == key)?;
        Some(self.pending.remove(at))
    }

    /// Keeps the buffers of a delivered [`Gathered`] for the next one.
    pub(crate) fn recycle(&mut self, mut gathered: Gathered) {
        gathered.entries.clear();
        gathered.arena.clear();
        self.spare.push(gathered);
    }

    /// Forgets what `key` has waiting: the mod is off or gone.
    pub(crate) fn drop_key(&mut self, key: ModKey) {
        if let Some(gathered) = self.take(key) {
            self.recycle(gathered);
        }
    }

    /// Forgets everything still waiting (the mods it was for are gone).
    pub(crate) fn clear(&mut self) {
        while let Some(gathered) = self.pending.pop() {
            self.recycle(gathered);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use avenue_mod_api::{
        BuildingPlacedEvent, CellRect, CellXZ, CommuteTripEvent, Date, Flow, Hooks, LotConfigId, Money, ObjRef,
        PlaceLotEvent, SimHost, Tgi, TickEvent, TrafficNetworkEvent, ZoneType,
    };

    use super::*;
    use crate::id::ModId;
    use crate::runtime::mods::{Instance, LoadedMod, Mods};
    use crate::runtime::registration::Registration;
    use crate::runtime::state::RunState;
    use crate::runtime::{Disabled, Timing, disable};
    use crate::screen::ModStatus;
    use crate::wasm::{Engine, WasmInstance};
    use crate::world::{Order, WorldView};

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

    fn trip(n: i32) -> CommuteTripEvent {
        CommuteTripEvent {
            origin: CellXZ { x: n, z: 0 },
            destination: CellXZ { x: 0, z: n },
            found: true,
            route: vec![CellXZ { x: n, z: n }],
            modes: vec![1],
            commuters: 1,
            cost: 1.0,
        }
    }

    fn placed(n: u64) -> BuildingPlacedEvent {
        BuildingPlacedEvent {
            building: ObjRef::from_raw(n),
            exemplar: Tgi { type_id: 1, group_id: 2, instance_id: 3 },
            rect: CellRect { x0: 0, z0: 0, x1: 1, z1: 1 },
        }
    }

    fn network(width: u32) -> TrafficNetworkEvent {
        TrafficNetworkEvent { cells: (width, width), tiles: Vec::new(), connections: Vec::new() }
    }

    fn place_lot() -> PlaceLotEvent {
        PlaceLotEvent { lot: LotConfigId(7), cell: CellXZ { x: 1, z: 1 }, zone: ZoneType(1) }
    }

    fn tick(mods: &mut Mods, out: &mut Vec<Order>) {
        mods.tick(&City, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, out);
    }

    /// A native mod that writes down every notice it gets; its subscriptions are the hooks the tests send.
    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Recorder {
        fn note(&self, line: String) {
            self.0.lock().expect("the journal").push(line);
        }
    }

    impl Hooks for Recorder {
        fn register(&self, _r: &mut dyn avenue_mod_api::Registrar) {}
        fn commute_trip(&self, _host: &mut dyn SimHost, e: &mut CommuteTripEvent) {
            self.note(format!("trip {}", e.origin.x));
        }
        fn building_placed(&self, _host: &mut dyn SimHost, e: &mut BuildingPlacedEvent) {
            self.note(format!("placed {}", e.building.raw()));
        }
        fn traffic_network(&self, _host: &mut dyn SimHost, e: &mut TrafficNetworkEvent) {
            self.note(format!("network {}", e.cells.0));
        }
        fn place_lot(&self, _host: &mut dyn SimHost, _e: &mut PlaceLotEvent) -> Flow {
            self.note("place_lot".to_owned());
            Flow::Continue
        }
        fn city_saving(&self, _host: &mut dyn SimHost) {
            self.note("saving".to_owned());
        }
        fn disabling(&self, _host: &mut dyn SimHost) {
            self.note("disabling".to_owned());
        }
    }

    const RECORDED: [Hook; 6] = [
        Hook::CommuteTrip,
        Hook::BuildingPlaced,
        Hook::TrafficNetwork,
        Hook::PlaceLot,
        Hook::CitySaving,
        Hook::Disabling,
    ];

    /// A host with one running native mod that records what it gets; `batching` as a batching guest would have it.
    fn recorder(batching: bool) -> (Mods, ModKey, Arc<Mutex<Vec<String>>>) {
        let journal = Arc::new(Mutex::new(Vec::new()));
        let mut registration = Registration::default();
        for hook in RECORDED {
            registration.subscribed.insert(hook);
        }
        let mut loaded = LoadedMod::new(
            ModId::new("recorder").expect("a valid id"),
            Instance::Native(Arc::new(Recorder(Arc::clone(&journal)))),
            registration,
            ModStatus::Loaded(RunState::Running),
            None,
        );
        loaded.batching = batching;
        let mut mods = Mods::none();
        let key = mods.push_loaded(loaded);
        mods.refresh_subscribed();
        (mods, key, journal)
    }

    fn journal(journal: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        std::mem::take(&mut *journal.lock().expect("the journal"))
    }

    /// The `abi2_batch.wat` guest, running, with its batching as `batching`.
    fn guest(batching: bool) -> (Mods, ModKey, Engine) {
        let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
        let text = include_str!("../../tests/fixtures/abi2_batch.wat");
        let module = engine.compile(&wat::parse_str(text).expect("valid text")).expect("it compiles");
        let (instance, registration) = WasmInstance::start(&module).expect("the guest starts");
        let mut loaded = LoadedMod::new(
            ModId::new("guest").expect("a valid id"),
            Instance::Wasm { module, instance: Box::new(instance) },
            registration,
            ModStatus::Loaded(RunState::Running),
            None,
        );
        loaded.batching = batching;
        let mut mods = Mods::none();
        let key = mods.push_loaded(loaded);
        mods.refresh_subscribed();
        (mods, key, engine)
    }

    /// The hooks of the guest's log lines, in order (the first field of each line).
    fn guest_hooks(mods: &Mods) -> Vec<u32> {
        mods.log_lines("guest")
            .iter()
            .filter_map(|line| line.split(' ').next())
            .filter_map(|hex| u32::from_str_radix(hex, 16).ok())
            .collect()
    }

    /// Behaviour: the hooks that gather are exactly the batchable notices of the API, `TrafficNetwork` keeping only
    /// its latest; every hook that answers, every lifecycle hook and every other notice stays immediate.
    #[test]
    fn only_the_batchable_notices_gather() {
        for index in 0..128 {
            let Some(hook) = Hook::from_index(index) else { continue };
            let expected = match hook {
                Hook::TrafficNetwork => Delivery::Latest,
                _ if hook.is_batchable() => Delivery::Batched,
                _ => Delivery::Immediate,
            };
            assert_eq!(delivery(hook), expected, "{}", hook.name());
            if expected != Delivery::Immediate {
                assert_eq!(hook.kind(), avenue_mod_api::HookKind::Notice, "{}", hook.name());
            }
        }
    }

    /// Behaviour: a mailbox writes a mod's events as runs of one hook each, in the order they came, and gives back
    /// each record as pushed; a `Latest` hook keeps only its last event, at the place it came.
    #[test]
    fn a_mailbox_keeps_order_and_coalesces_latest() {
        let mut mailbox = Mailbox::default();
        let a = ModKey::DANGLING;
        assert!(mailbox.is_empty());
        mailbox.push(a, Hook::CommuteTrip, &[1]);
        mailbox.push(a, Hook::CommuteTrip, &[2]);
        mailbox.push(a, Hook::TrafficNetwork, &[9]);
        mailbox.push(a, Hook::BuildingPlaced, &[3]);
        mailbox.push(a, Hook::TrafficNetwork, &[10]);
        mailbox.push(a, Hook::CommuteTrip, &[4]);
        assert_eq!(mailbox.bytes_of(a), 5);
        let gathered = mailbox.take(a).expect("it waits");
        let records: Vec<(Hook, Vec<u8>)> = gathered.records().map(|(hook, bytes)| (hook, bytes.to_vec())).collect();
        assert_eq!(
            records,
            vec![
                (Hook::CommuteTrip, vec![1]),
                (Hook::CommuteTrip, vec![2]),
                (Hook::BuildingPlaced, vec![3]),
                (Hook::TrafficNetwork, vec![10]),
                (Hook::CommuteTrip, vec![4]),
            ]
        );
        let mut batch = Vec::new();
        assert_eq!(gathered.write_batch(&mut batch), 5);
        let mut expected = Vec::new();
        for (hook, count, records) in [
            (Hook::CommuteTrip, 2u32, &[1u8, 2][..]),
            (Hook::BuildingPlaced, 1, &[3]),
            (Hook::TrafficNetwork, 1, &[10]),
            (Hook::CommuteTrip, 1, &[4]),
        ] {
            BatchHeader { hook: hook.wire_id(), count }.encode(&mut expected);
            expected.extend_from_slice(records);
        }
        assert_eq!(batch, expected);
        assert_eq!(gathered.first_hook(), Some(Hook::CommuteTrip));
        mailbox.recycle(gathered);
        assert!(mailbox.is_empty() && mailbox.take(a).is_none());
    }

    /// Behaviour: a replaced `Latest` event between two runs of one hook does not split them, and a replaced
    /// record at the end of the arena gives its bytes back.
    #[test]
    fn a_replaced_latest_event_leaves_no_trace() {
        let mut mailbox = Mailbox::default();
        let key = ModKey::DANGLING;
        mailbox.push(key, Hook::CommuteTrip, &[1]);
        mailbox.push(key, Hook::TrafficNetwork, &[7, 7, 7]);
        mailbox.push(key, Hook::TrafficNetwork, &[8]);
        assert_eq!(mailbox.bytes_of(key), 2, "the replaced record is gone");
        let gathered = mailbox.take(key).expect("it waits");
        let mut batch = Vec::new();
        assert_eq!(gathered.write_batch(&mut batch), 2);
        mailbox.recycle(gathered);
        mailbox.push(key, Hook::CommuteTrip, &[1]);
        mailbox.push(key, Hook::TrafficNetwork, &[7]);
        mailbox.push(key, Hook::CommuteTrip, &[2]);
        mailbox.push(key, Hook::TrafficNetwork, &[8]);
        let gathered = mailbox.take(key).expect("it waits");
        assert_eq!(gathered.write_batch(&mut batch), 3);
        let mut expected = Vec::new();
        BatchHeader { hook: Hook::CommuteTrip.wire_id(), count: 2 }.encode(&mut expected);
        expected.extend_from_slice(&[1, 2]);
        BatchHeader { hook: Hook::TrafficNetwork.wire_id(), count: 1 }.encode(&mut expected);
        expected.push(8);
        assert_eq!(batch, expected);
    }

    /// Behaviour: a batching mod gets a tick's notices at the start of the next tick, once, in the order they
    /// happened; the delivery is one charged call.
    #[test]
    fn notices_are_delivered_once_per_tick_in_order() {
        let (mut mods, key, journal_of) = recorder(true);
        let mut out = Vec::new();
        for n in 0..50 {
            mods.commute_trip(&City, &mut trip(n), &mut out);
        }
        for n in 0..3 {
            mods.building_placed(&City, &mut placed(n), &mut out);
        }
        assert!(journal(&journal_of).is_empty(), "nothing reaches the mod before the flush");
        tick(&mut mods, &mut out);
        let mut expected: Vec<String> = (0..50).map(|n| format!("trip {n}")).collect();
        expected.extend((0..3).map(|n| format!("placed {n}")));
        assert_eq!(journal(&journal_of), expected);
        assert_eq!(mods.loaded.get(key).expect("the mod").stats.calls, 1, "one call for the whole batch");
        tick(&mut mods, &mut out);
        assert!(journal(&journal_of).is_empty(), "delivered once");
    }

    /// Behaviour: the real batching guest gets a tick's notices at the next tick, in order, after nothing at the time.
    #[test]
    fn a_batching_guest_gets_its_notices_at_the_tick_in_order() {
        let (mut mods, _key, _engine) = guest(true);
        let mut out = Vec::new();
        mods.commute_trip(&City, &mut trip(1), &mut out);
        mods.building_placed(&City, &mut placed(1), &mut out);
        mods.commute_trip(&City, &mut trip(2), &mut out);
        assert!(guest_hooks(&mods).is_empty(), "nothing before the flush");
        tick(&mut mods, &mut out);
        assert_eq!(guest_hooks(&mods), vec![avenue_mod_api::abi::BATCH_HOOK]);
    }

    /// Behaviour: an immediate hook to a batching mod first delivers what the mod has waiting, so it sees
    /// `BuildingPlaced` before the later `PlaceLot`.
    #[test]
    fn an_immediate_hook_flushes_first() {
        let (mut mods, _key, journal_of) = recorder(true);
        let mut out = Vec::new();
        mods.building_placed(&City, &mut placed(5), &mut out);
        assert_eq!(mods.place_lot(&City, &mut place_lot(), &mut out), Flow::Continue);
        assert_eq!(journal(&journal_of), vec!["placed 5".to_owned(), "place_lot".to_owned()]);
        let (mut mods, _key, _engine) = guest(true);
        mods.building_placed(&City, &mut placed(5), &mut out);
        mods.place_lot(&City, &mut place_lot(), &mut out);
        assert_eq!(guest_hooks(&mods), vec![avenue_mod_api::abi::BATCH_HOOK, 9]);
    }

    /// Behaviour: of three `TrafficNetwork` events in one tick a batching mod gets only the last.
    #[test]
    fn latest_keeps_only_the_last_traffic_network() {
        let (mut mods, _key, journal_of) = recorder(true);
        let mut out = Vec::new();
        for width in [10, 20, 30] {
            mods.traffic_network(&City, &mut network(width), &mut out);
        }
        tick(&mut mods, &mut out);
        assert_eq!(journal(&journal_of), vec!["network 30".to_owned()]);
        let (mut mods, _key, _engine) = guest(true);
        for width in [10, 20, 30] {
            mods.traffic_network(&City, &mut network(width), &mut out);
        }
        tick(&mut mods, &mut out);
        let lines = mods.log_lines("guest");
        assert_eq!(lines.len(), 1);
        // One BATCH_HOOK crossing with 1 TrafficNetwork (hook 5) record: 8-byte header + 16-byte record = 0x18.
        assert_eq!(lines[0], "ffffffff 00000018 00000005");
    }

    /// Behaviour: a mod that does not batch (a native mod, a v1 guest) gets every notice at once, one call each.
    #[test]
    fn a_v1_guest_gets_every_notice_immediately() {
        let (mut mods, key, journal_of) = recorder(false);
        let mut out = Vec::new();
        for n in 0..4 {
            mods.commute_trip(&City, &mut trip(n), &mut out);
        }
        assert_eq!(journal(&journal_of).len(), 4);
        assert_eq!(mods.loaded.get(key).expect("the mod").stats.calls, 4);
        let (mut mods, _key, _engine) = guest(false);
        for n in 0..4 {
            mods.commute_trip(&City, &mut trip(n), &mut out);
        }
        assert_eq!(guest_hooks(&mods), vec![4; 4]);
    }

    /// Behaviour: a hook the mod asked to get one by one (`Registrar::immediate`) is not gathered; its other
    /// batchable hooks still are.
    #[test]
    fn immediate_opt_out_is_honoured() {
        let (mut mods, key, journal_of) = recorder(true);
        mods.loaded.get_mut(key).expect("the mod").registration.immediate.insert(Hook::CommuteTrip);
        let mut out = Vec::new();
        mods.building_placed(&City, &mut placed(1), &mut out);
        mods.commute_trip(&City, &mut trip(1), &mut out);
        mods.commute_trip(&City, &mut trip(2), &mut out);
        // The opted-out trip is delivered at once, and the waiting placement goes first.
        assert_eq!(journal(&journal_of), vec!["placed 1", "trip 1", "trip 2"]);
        mods.building_placed(&City, &mut placed(2), &mut out);
        assert!(journal(&journal_of).is_empty(), "BuildingPlaced still gathers");
    }

    /// Behaviour: what a mod has waiting is delivered before a save's `CitySaving`, and before the `Disabling` of a
    /// live unload; a mod switched off by the host loses it.
    #[test]
    fn lifecycle_and_save_flush() {
        let (mut mods, key, journal_of) = recorder(true);
        let mut out = Vec::new();
        mods.commute_trip(&City, &mut trip(1), &mut out);
        mods.notify_city_saving(&City, &mut out);
        assert_eq!(journal(&journal_of), vec!["trip 1", "saving"]);
        mods.commute_trip(&City, &mut trip(2), &mut out);
        assert!(mods.unload(key, &City, &mut out).is_some());
        assert_eq!(journal(&journal_of), vec!["trip 2", "disabling"]);
        assert!(mods.session.mailbox.is_empty());

        let (mut mods, key, journal_of) = recorder(true);
        mods.commute_trip(&City, &mut trip(3), &mut out);
        let Mods { session, loaded, .. } = &mut mods;
        disable(session, key, loaded.get_mut(key).expect("the mod"), Disabled::RebuildFailed);
        assert!(mods.session.mailbox.is_empty(), "a switched-off mod's notices are dropped");
        tick(&mut mods, &mut out);
        assert!(journal(&journal_of).is_empty());
    }

    /// Behaviour: a lifecycle hook nobody subscribes to still delivers what waits (the save collects what the mods
    /// did), and the frame's flush while paused does too.
    #[test]
    fn a_paused_frame_and_any_lifecycle_flush() {
        let (mut mods, _key, journal_of) = recorder(true);
        let mut out = Vec::new();
        mods.commute_trip(&City, &mut trip(1), &mut out);
        mods.notify_city_opened(&City, &mut out);
        assert_eq!(journal(&journal_of), vec!["trip 1"]);
        mods.commute_trip(&City, &mut trip(2), &mut out);
        mods.flush_notices(&City, &mut out);
        assert_eq!(journal(&journal_of), vec!["trip 2"]);
    }

    /// Behaviour: a mod with a full batch gets it before the next event joins, so a batch always fits the inbox.
    #[test]
    fn a_full_batch_leaves_before_it_overflows() {
        let (mut mods, key, journal_of) = recorder(true);
        let mut out = Vec::new();
        let record = avenue_mod_api::wire::to_bytes(&trip(0)).len();
        let fit = BATCH_BYTES.div_ceil(record);
        for n in 0..i32::try_from(fit).expect("small") {
            mods.commute_trip(&City, &mut trip(n), &mut out);
        }
        assert!(journal(&journal_of).is_empty());
        assert!(mods.session.mailbox.bytes_of(key) >= BATCH_BYTES);
        mods.commute_trip(&City, &mut trip(-1), &mut out);
        assert_eq!(journal(&journal_of).len(), fit, "the full batch left");
        assert_eq!(mods.session.mailbox.bytes_of(key), record, "the new event waits alone");
    }

    /// Behaviour: two runs of the same events give the same guest log and the same command stream.
    #[test]
    fn deterministic_batches_repeat() {
        let run = || {
            let (mut mods, _key, _engine) = guest(true);
            let mut out = Vec::new();
            for step in 0..3 {
                for n in 0..5 {
                    mods.commute_trip(&City, &mut trip(step * 10 + n), &mut out);
                }
                mods.traffic_network(&City, &mut network(u32::try_from(step).expect("small")), &mut out);
                mods.building_placed(&City, &mut placed(u64::try_from(step).expect("small")), &mut out);
                tick(&mut mods, &mut out);
            }
            mods.notify_city_saving(&City, &mut out);
            let lines: Vec<String> = mods.log_lines("guest").iter().map(|line| (*line).to_owned()).collect();
            (lines, format!("{out:?}"))
        };
        let (first, second) = (run(), run());
        // 3 batched tick flushes + 1 CitySaving = 4 crossings (down from 22 individual crossings).
        assert_eq!(first.0.len(), 4);
        assert_eq!(first, second);
    }
}
