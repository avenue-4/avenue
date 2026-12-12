//! Versioned interfaces between mods (API 1.3): the message queue and the retained read models.
//!
//! A mod lists the interfaces it provides or uses in its manifest (`[[interfaces]]`, resolved at load by
//! `order.rs`) and opts in to the ones it takes messages on (`Registrar::interface_handler`, declaration 8). Its
//! `InterfaceCommand`s are counted against its quota when it sends them ([`Interfaces::send`]: at most
//! [`INTERFACE_MESSAGES_PER_TICK`] commands and [`INTERFACE_BYTES_PER_TICK`] payload bytes per tick, the next ones
//! refused with a `Quota` receipt) and wait for the next tick boundary.
//!
//! At the start of each tick, right after the waiting notices ([`Mods::deliver_interface_messages`]):
//! - each waiting command is checked against its sender's manifest, the senders in load order and each sender's
//!   commands in send order (producer order). A mod may send on an interface it provides, or on one it uses while a
//!   running mod provides it (the reply channel), and publish only what it provides; anything else is refused with a
//!   `NotProvided` receipt.
//! - a message goes to every other running mod that lists the interface and opted in to it. A receiver's queue holds
//!   [`MAX_INTERFACE_MESSAGES`]; past it the oldest message is dropped, counted, and the receiver asked to resync.
//! - the messages of a sender that stopped running before they were delivered are dropped the same way, and when a
//!   provider stops running every receiver of its interfaces is asked to resync.
//! - when a mod that uses an interface stops running (disabled, unloaded or switched off), each running provider of
//!   that interface that opted in to it gets one host notice naming it (`INTERFACE_USER_LEFT`, sequence 0), ahead of
//!   the boundary's messages, so a provider drops the user's state without the user renewing it every tick.
//! - each receiver gets its messages in one `InterfaceMessages` call. What it sends there waits for the next tick,
//!   so mods answering each other move one hop per tick and never call each other.
//!
//! A provider's `Publish` is its read model of the interface ([`ReadModels`]): kept from the boundary after it was
//! sent, read by any mod with `sim-read` through `Query::ReadModel`, dropped when the provider stops running or the
//! city closes, never saved. The boundary also runs in a tick with no mod left running, so the models of the last
//! provider to stop go then too.
//!
//! A receiver's commands run under its own capabilities (`commands.rs`): nothing a sender may do is relayed. None of
//! this runs while no loaded mod lists an interface and none sends on one, so a game without such mods is unchanged.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use avenue_mod_api::command::{INTERFACE_BYTES_PER_TICK, INTERFACE_MESSAGES_PER_TICK};
use avenue_mod_api::{
    Command, Hook, INTERFACE_USER_LEFT, InterfaceCommand, InterfaceMessage, InterfaceMessagesEvent,
    MAX_INTERFACE_MESSAGES, NOT_PROVIDED, QueryReply, ReadModelData, ReceiptReason,
};

use super::commands::push_refusal;
use super::mods::Mods;
use super::slots::ModKey;
use super::{EventWire, call_sim, may_call};
use crate::id::ModId;
use crate::manifest::Interface;
use crate::world::{Order, WorldView};

/// An interface as the queue keys it: the name and the major.
type Name = (String, u16);

/// An interface command accepted at send, waiting for the next tick boundary.
struct Outgoing {
    sender: ModId,
    /// The sender's count of its messages; 0 for a publish.
    sequence: u64,
    command: InterfaceCommand,
}

/// What one sender used of its quota in the step it was last counted in.
#[derive(Default)]
struct Used {
    step: u64,
    commands: u32,
    bytes: usize,
}

/// The messages waiting for one receiver, and what it lost since its last batch.
#[derive(Default)]
struct Inbox {
    messages: VecDeque<InterfaceMessage>,
    dropped: u32,
    resync: bool,
}

impl Inbox {
    fn push(&mut self, message: InterfaceMessage) {
        if self.messages.len() >= MAX_INTERFACE_MESSAGES {
            self.messages.pop_front();
            self.lose(1);
        }
        self.messages.push_back(message);
    }

    fn lose(&mut self, count: u32) {
        self.dropped = self.dropped.saturating_add(count);
        self.resync = true;
    }

    fn is_due(&self) -> bool {
        !self.messages.is_empty() || self.resync
    }
}

/// A provider's last published read model of one interface.
struct ReadModel {
    /// Moves on every publish of the interface by the provider.
    revision: u64,
    bytes: Vec<u8>,
}

/// The read models as of the last tick boundary, by provider and interface: what `Query::ReadModel` reads
/// ([`ReadModels::reply`]). A publish joins them at the boundary after it was sent; a provider that stops running
/// loses its models, and closing the city drops them all. They are never saved: a provider publishes again after a
/// load.
#[derive(Default)]
pub(crate) struct ReadModels(BTreeMap<(ModId, Name), ReadModel>);

impl ReadModels {
    fn find(&self, provider: &str, interface: &str, major: u16) -> Option<&ReadModel> {
        self.0
            .iter()
            .find(|((id, name), _)| id.as_str() == provider && name.0 == interface && name.1 == major)
            .map(|(_, model)| model)
    }

    /// The answer of `Query::ReadModel`: the model `provider` last published for `interface@major`, or `None`.
    pub(crate) fn reply(&self, provider: &str, interface: &str, major: u16) -> QueryReply {
        QueryReply::ReadModel(
            self.find(provider, interface, major)
                .map(|model| ReadModelData { revision: model.revision, bytes: model.bytes.clone() }),
        )
    }
}

/// A loaded mod that lists interfaces, as one delivery sees it.
struct Member {
    id: ModId,
    key: ModKey,
    running: bool,
    rows: Vec<Interface>,
    handlers: Vec<Name>,
}

impl Member {
    fn lists(&self, name: &Name) -> bool {
        self.rows.iter().any(|row| row.is(&name.0, name.1))
    }

    fn provides(&self, name: &Name) -> bool {
        self.rows.iter().any(|row| row.provides() && row.is(&name.0, name.1))
    }

    /// The interfaces the mod lists as a user (not as their provider).
    fn uses(&self) -> impl Iterator<Item = Name> + '_ {
        self.rows.iter().filter(|row| !row.provides()).map(|row| (row.name.clone(), row.major))
    }

    /// Whether a message on `name` reaches the mod: it runs, lists the interface and opted in to it.
    fn receives(&self, name: &Name) -> bool {
        self.running && self.lists(name) && self.handlers.contains(name)
    }
}

/// The interface messages in flight and the read models, for one host.
#[derive(Default)]
pub(crate) struct Interfaces {
    outbox: Vec<Outgoing>,
    quota: BTreeMap<ModId, Used>,
    sequences: BTreeMap<ModId, u64>,
    inboxes: BTreeMap<ModId, Inbox>,
    /// The revision of the load order the rows below were read for (`Mods::order_revision`).
    known_revision: u64,
    /// The `[[interfaces]]` rows of each load that lists any, in load order, read once from its manifest.
    rows: Vec<(ModKey, Vec<Interface>)>,
    /// The running providers of each interface at the last delivery.
    providers: BTreeSet<(ModId, Name)>,
    /// The running users of each interface at the last delivery.
    users: BTreeSet<(ModId, Name)>,
    /// The read models, by provider and interface, as of the last delivery.
    pub(crate) models: ReadModels,
    /// Loads the tick boundary looked at to learn the rows and list the members (a cost probe for tests).
    looked_at: u64,
}

impl Interfaces {
    /// Takes `command` of `sender` in `step` for the next tick boundary, or refuses it past the sender's quota of the
    /// step ([`NOT_PROVIDED`] is decided at delivery, where the manifests are at hand).
    ///
    /// # Errors
    /// The quota refusal text, which the sender gets as a `Quota` receipt.
    pub(crate) fn send(&mut self, sender: &ModId, step: u64, command: InterfaceCommand) -> Result<(), String> {
        let used = self.quota.entry(sender.clone()).or_default();
        if used.step != step {
            *used = Used { step, ..Used::default() };
        }
        let bytes = match &command {
            InterfaceCommand::Send { bytes, .. } | InterfaceCommand::Publish { bytes, .. } => bytes.len(),
        };
        if used.commands >= INTERFACE_MESSAGES_PER_TICK || used.bytes + bytes > INTERFACE_BYTES_PER_TICK {
            return Err(avenue_mod_api::INTERFACE_QUOTA.to_owned());
        }
        used.commands += 1;
        used.bytes += bytes;
        let sequence = match command {
            InterfaceCommand::Send { .. } => {
                let last = self.sequences.entry(sender.clone()).or_default();
                *last += 1;
                *last
            }
            InterfaceCommand::Publish { .. } => 0,
        };
        self.outbox.push(Outgoing { sender: sender.clone(), sequence, command });
        Ok(())
    }

    /// The city closed: its read models go, and so do the publishes still waiting for a boundary (they describe the
    /// city that closed).
    pub(crate) fn city_closed(&mut self) {
        self.models.0.clear();
        self.outbox.retain(|outgoing| !matches!(outgoing.command, InterfaceCommand::Publish { .. }));
    }

    /// The loads whose rows are held, in the order they are held.
    #[cfg(test)]
    fn listing(&self) -> Vec<ModKey> {
        self.rows.iter().map(|(key, _)| *key).collect()
    }

    /// Whether there is nothing to do: no load lists an interface and nothing waits.
    fn is_idle(&self) -> bool {
        self.rows.is_empty()
            && self.outbox.is_empty()
            && self.inboxes.is_empty()
            && self.providers.is_empty()
            && self.users.is_empty()
    }
}

impl Mods {
    /// The read model `provider` last published for `interface@major` and its revision, as of the last tick boundary:
    /// a publish is visible from the tick after it was sent, and gone once its provider stops running or the city
    /// closes. What a `Query::ReadModel` answer reads.
    #[must_use]
    pub fn interface_read_model(&self, provider: &str, interface: &str, major: u16) -> Option<(u64, &[u8])> {
        let model = self.session.interfaces.models.find(provider, interface, major)?;
        Some((model.revision, model.bytes.as_slice()))
    }

    /// The tick boundary of the interface queue: routes what was sent since the last one, then gives each receiver its
    /// batch, in load order. Called once per tick, right after the waiting notices.
    pub(crate) fn deliver_interface_messages(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        self.learn_interface_rows();
        if self.session.interfaces.is_idle() {
            return;
        }
        let members = self.interface_members();
        self.resync_lost_providers(&members);
        self.tell_providers_of_users_left(&members);
        self.route_interface_commands(&members);
        let interfaces = &mut self.session.interfaces;
        interfaces
            .models
            .0
            .retain(|(provider, name), _| members.iter().any(|m| m.running && m.id == *provider && m.provides(name)));
        interfaces.inboxes.retain(|id, _| members.iter().any(|member| member.running && member.id == *id));
        for member in &members {
            let Some(loaded) = self.loaded.get_mut(member.key) else { continue };
            let due = self.session.interfaces.inboxes.get(&member.id).is_some_and(Inbox::is_due);
            if !due || !loaded.registration.subscribed.contains(Hook::InterfaceMessages) {
                continue;
            }
            // A throttled receiver off its beat keeps its queue for a later tick.
            if !may_call(&self.session, loaded, Some(Hook::InterfaceMessages)) {
                continue;
            }
            self.session.counters.visited += 1;
            let Some(inbox) = self.session.interfaces.inboxes.remove(&member.id) else { continue };
            let mut event = InterfaceMessagesEvent {
                messages: inbox.messages.into(),
                dropped: inbox.dropped,
                resync: inbox.resync,
            };
            let mut wire = EventWire::take(&mut self.session);
            let input = wire.input_for(loaded, &event);
            call_sim(
                &mut self.session,
                member.key,
                &mut *loaded,
                world,
                Some(Hook::InterfaceMessages),
                input,
                out,
                |hooks, host| hooks.interface_messages(host, &mut event),
                |_| (),
            );
            wire.put_back(&mut self.session);
        }
        self.refresh_if_dirty();
    }

    /// Reads the `[[interfaces]]` rows of the loads again when the load order changed since they were read: a
    /// number compared each tick, the order walked only after it moved.
    fn learn_interface_rows(&mut self) {
        let interfaces = &mut self.session.interfaces;
        if interfaces.known_revision == self.order_revision {
            return;
        }
        interfaces.known_revision = self.order_revision;
        interfaces.rows.clear();
        interfaces.looked_at += self.order.len() as u64;
        for &key in &self.order {
            let Some(loaded) = self.loaded.get(key) else { continue };
            let Some(available) = self.catalog.get(loaded.id.as_str()) else { continue };
            if !available.manifest.interfaces.is_empty() {
                interfaces.rows.push((key, available.manifest.interfaces.clone()));
            }
        }
    }

    /// The loads that list interfaces, in load order, with whether each runs and what it opted in to.
    fn interface_members(&mut self) -> Vec<Member> {
        let interfaces = &mut self.session.interfaces;
        interfaces.looked_at += interfaces.rows.len() as u64;
        interfaces
            .rows
            .iter()
            .filter_map(|(key, rows)| {
                let loaded = self.loaded.get(*key)?;
                let handlers = loaded.registration.interface_handlers.clone();
                Some(Member {
                    id: loaded.id.clone(),
                    key: *key,
                    running: loaded.is_active(),
                    rows: rows.clone(),
                    handlers,
                })
            })
            .collect()
    }

    /// Asks every receiver of an interface whose provider ran at the last delivery and runs no more to resync.
    fn resync_lost_providers(&mut self, members: &[Member]) {
        let interfaces = &mut self.session.interfaces;
        let running: BTreeSet<(ModId, Name)> = members
            .iter()
            .filter(|member| member.running)
            .flat_map(|member| {
                member
                    .rows
                    .iter()
                    .filter(|row| row.provides())
                    .map(|row| (member.id.clone(), (row.name.clone(), row.major)))
            })
            .collect();
        for (_, name) in interfaces.providers.difference(&running) {
            for member in members.iter().filter(|member| member.receives(name)) {
                interfaces.inboxes.entry(member.id.clone()).or_default().resync = true;
            }
        }
        interfaces.providers = running;
    }

    /// Gives each running provider of an interface, opted in to it, one `INTERFACE_USER_LEFT` notice per user of it
    /// that ran at the last delivery and runs no more, the users in id order.
    fn tell_providers_of_users_left(&mut self, members: &[Member]) {
        let interfaces = &mut self.session.interfaces;
        let running: BTreeSet<(ModId, Name)> = members
            .iter()
            .filter(|member| member.running)
            .flat_map(|member| member.uses().map(|name| (member.id.clone(), name)))
            .collect();
        for (user, name) in interfaces.users.difference(&running) {
            for member in members.iter().filter(|member| member.provides(name) && member.receives(name)) {
                let notice = InterfaceMessage {
                    from: user.as_str().to_owned(),
                    interface: name.0.clone(),
                    major: name.1,
                    kind: INTERFACE_USER_LEFT,
                    sequence: 0,
                    bytes: Vec::new(),
                };
                interfaces.inboxes.entry(member.id.clone()).or_default().push(notice);
            }
        }
        interfaces.users = running;
    }

    /// Checks and routes every command sent since the last boundary, in producer order.
    fn route_interface_commands(&mut self, members: &[Member]) {
        let mut outbox = std::mem::take(&mut self.session.interfaces.outbox);
        let position = |id: &ModId| members.iter().position(|member| member.id == *id).unwrap_or(usize::MAX);
        // A stable sort: each sender's commands keep their send order.
        outbox.sort_by_key(|outgoing| position(&outgoing.sender));
        for Outgoing { sender, sequence, command } in outbox {
            let name: Name = (command.interface().0.to_owned(), command.interface().1);
            let from = members.iter().find(|member| member.id == sender);
            let running = from.is_some_and(|member| member.running)
                || (from.is_none()
                    && self
                        .key_of(sender.as_str())
                        .and_then(|key| self.loaded.get(key))
                        .is_some_and(|l| l.is_active()));
            let receivers = members.iter().filter(|member| member.id != sender && member.receives(&name));
            let interfaces = &mut self.session.interfaces;
            if !running {
                // Its sender stopped running before the boundary: the message is lost to its receivers.
                if matches!(command, InterfaceCommand::Send { .. }) {
                    for member in receivers {
                        interfaces.inboxes.entry(member.id.clone()).or_default().lose(1);
                    }
                }
                continue;
            }
            let provides = from.is_some_and(|member| member.provides(&name));
            let allowed = match &command {
                InterfaceCommand::Send { .. } => {
                    provides
                        || (from.is_some_and(|member| member.lists(&name))
                            && members.iter().any(|member| member.running && member.provides(&name)))
                }
                InterfaceCommand::Publish { .. } => provides,
            };
            if !allowed {
                let Some(loaded) = self.key_of(sender.as_str()).and_then(|key| self.loaded.get_mut(key)) else {
                    continue;
                };
                let command = Command::Interface(command);
                push_refusal(loaded, &command, ReceiptReason::NotProvided);
                loaded.push_log(format!("the interface command was dropped: {NOT_PROVIDED}"));
                continue;
            }
            match command {
                InterfaceCommand::Send { interface, major, kind, bytes } => {
                    for member in receivers {
                        let message = InterfaceMessage {
                            from: sender.as_str().to_owned(),
                            interface: interface.clone(),
                            major,
                            kind,
                            sequence,
                            bytes: bytes.clone(),
                        };
                        interfaces.inboxes.entry(member.id.clone()).or_default().push(message);
                    }
                }
                InterfaceCommand::Publish { bytes, .. } => {
                    let model = interfaces
                        .models
                        .0
                        .entry((sender, name))
                        .or_insert(ReadModel { revision: 0, bytes: Vec::new() });
                    model.revision += 1;
                    model.bytes = bytes;
                }
            }
        }
    }
}

#[cfg(test)]
mod revision_tests {
    //! The tick boundary of the interface queue costs the same with 1 or 100 loaded mods when nothing about the
    //! interfaces changed, and every change of the load order (boot, live enable, disable and reload) makes it read
    //! the `[[interfaces]]` rows again.

    use std::cell::RefCell;
    use std::path::Path;

    use avenue_mod_api::{
        API, CellXZ, Command, Date, Hook, Hooks, InterfaceCommand, InterfaceMessagesEvent, Money, NativeMod, ObjRef,
        Registrar, Scope, SimHost, TickEvent, ZoneType,
    };

    use crate::choices::{ChoiceStore, Choices};
    use crate::discovery::Linked;
    use crate::id::ModId;
    use crate::paths::ModPaths;
    use crate::runtime::limits::{Timing, run_inline};
    use crate::runtime::mods::{LoadOptions, Mods};
    use crate::world::WorldView;

    const FARES: &str = "transit.fares";

    thread_local! {
        /// Each batch a receiver got, as `<tag> <message count>`.
        static GOT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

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
        fn saved_id(&self, _object: ObjRef) -> Option<u64> {
            None
        }
    }

    /// The provider: sends one message on the interface every tick.
    #[derive(Default)]
    struct Provider;

    impl Hooks for Provider {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::Tick);
            r.interface_handler(FARES, 1);
        }
        fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
            let send = InterfaceCommand::Send { interface: FARES.to_owned(), major: 1, kind: 1, bytes: Vec::new() };
            host.command(Command::Interface(send));
        }
    }

    /// A user of the interface that notes every batch it gets.
    #[derive(Default)]
    struct User;

    impl Hooks for User {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::Tick);
            r.interface_handler(FARES, 1);
        }
        fn interface_messages(&self, _host: &mut dyn SimHost, e: &mut InterfaceMessagesEvent) {
            GOT.with(|got| got.borrow_mut().push(format!("user {}", e.messages.len())));
        }
    }

    /// A mod that lists no interface and only listens to `Month`.
    #[derive(Default)]
    struct Idle;

    impl Hooks for Idle {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::Month);
        }
    }

    fn entry<H: Hooks + Default + 'static>() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } }
    }

    fn manifest(id: &str, extra: &str) -> &'static str {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
             capabilities = []\n{extra}\n[native]\nbuild = \"test\"\n"
        );
        Box::leak(text.into_boxed_str())
    }

    const PROVIDES: &str = "[[interfaces]]\nprovides = \"transit.fares@1\"";
    const USES: &str = "[dependencies]\nfares = \"1\"\n[[interfaces]]\nuses = \"transit.fares@1\"";

    /// The linked mods: `idle` mods that list no interface, then the provider and the user when `pair`.
    fn linked(idle: usize, pair: bool) -> Vec<Linked> {
        let mut linked: Vec<Linked> = (0..idle)
            .map(|n| Linked { locales: &[], manifest: manifest(&format!("idle_{n:03}"), ""), entry: entry::<Idle> })
            .collect();
        if pair {
            linked.push(Linked { locales: &[], manifest: manifest("fares", PROVIDES), entry: entry::<Provider> });
            linked.push(Linked { locales: &[], manifest: manifest("user", USES), entry: entry::<User> });
        }
        linked
    }

    /// Loads `linked` with every mod trusted and the ones in `enabled` on.
    fn boot(dir: &Path, linked: Vec<Linked>, enabled: &[String]) -> Mods {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        for manifest in linked.iter().map(|linked| linked.manifest) {
            choices.set_trusted(format!("{}@1.0.0", manifest.split('"').nth(1).expect("an id")), true);
        }
        for id in enabled {
            choices.set_enabled(ModId::new(id).expect("a valid id"), true);
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        GOT.with(|got| got.borrow_mut().clear());
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked,
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        assert!(mods.problems().is_empty(), "{:?}", mods.problems());
        assert_eq!(mods.load_order().len(), enabled.len(), "every enabled mod loads");
        mods
    }

    fn ids(idle: usize, pair: bool) -> Vec<String> {
        let mut ids: Vec<String> = (0..idle).map(|n| format!("idle_{n:03}")).collect();
        if pair {
            ids.extend(["fares".to_owned(), "user".to_owned()]);
        }
        ids
    }

    /// Runs one tick; gives back the batches it delivered.
    fn tick(mods: &mut Mods) -> Vec<String> {
        let mut out = Vec::new();
        mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
        GOT.with(|got| std::mem::take(&mut *got.borrow_mut()))
    }

    /// The loads the boundary looked at in one steady tick (after three warm-up ticks).
    fn steady_cost(mods: &mut Mods) -> u64 {
        for _ in 0..3 {
            tick(mods);
        }
        let before = mods.session.interfaces.looked_at;
        tick(mods);
        mods.session.interfaces.looked_at - before
    }

    /// The ids of the loads whose rows the boundary holds, in the order it holds them.
    fn listing(mods: &Mods) -> Vec<String> {
        mods.session
            .interfaces
            .listing()
            .into_iter()
            .map(|key| mods.loaded.get(key).map_or_else(|| "<gone>".to_owned(), |l| l.id.as_str().to_owned()))
            .collect()
    }

    /// Behaviour: with no mod listing an interface, a steady tick's interface boundary looks at no load, whether 1 or
    /// 100 mods are loaded.
    /// Why: W62: the boundary compared the whole load order every tick, a cost of every idle loaded mod.
    #[test]
    fn the_idle_boundary_looks_at_no_load_with_1_or_100_mods() {
        let costs: Vec<u64> = [1, 100]
            .into_iter()
            .map(|idle| {
                let dir = tempfile::tempdir().expect("a temp folder");
                let mut mods = boot(dir.path(), linked(idle, false), &ids(idle, false));
                steady_cost(&mut mods)
            })
            .collect();
        assert_eq!(costs, [0, 0]);
    }

    /// Behaviour: with a provider and a user among 0 or 98 idle mods, a steady tick's boundary looks at the two of
    /// them only, and the user gets its message each tick.
    /// Why: W62: the boundary walked every loaded mod to list its members.
    #[test]
    fn the_boundary_looks_only_at_the_mods_that_list_interfaces() {
        let costs: Vec<u64> = [0, 98]
            .into_iter()
            .map(|idle| {
                let dir = tempfile::tempdir().expect("a temp folder");
                let mut mods = boot(dir.path(), linked(idle, true), &ids(idle, true));
                let cost = steady_cost(&mut mods);
                assert_eq!(tick(&mut mods), ["user 1"]);
                cost
            })
            .collect();
        assert_eq!(costs, [2, 2]);
    }

    /// Behaviour: at boot the boundary learns the rows of the loads that list interfaces, in load order.
    /// Why: W62: the rows are read again only when the load order moved; the boot builds the order.
    #[test]
    fn the_rows_are_learned_after_boot() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = boot(dir.path(), linked(3, true), &ids(3, true));
        tick(&mut mods);
        assert_eq!(listing(&mods), ["fares", "user"]);
        assert_eq!(tick(&mut mods), ["user 1"]);
    }

    /// Behaviour: a user enabled live gets the provider's messages from the boundary after its first tick.
    /// Why: W62: a live enable changes the load order, so the rows must be read again.
    #[test]
    fn a_user_enabled_live_is_learned() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = boot(dir.path(), linked(2, true), &["idle_000".to_owned(), "fares".to_owned()]);
        tick(&mut mods);
        assert_eq!(listing(&mods), ["fares"]);
        mods.enable_live_in(&World, "user", &mut Vec::new()).expect("the user goes on");
        tick(&mut mods);
        assert_eq!(listing(&mods), ["fares", "user"]);
        assert_eq!(tick(&mut mods), ["user 1"]);
    }

    /// Behaviour: once the provider is disabled live (the user goes off with it), the boundary holds no rows and a
    /// steady tick looks at no load again.
    /// Why: W62: a live disable changes the load order; stale rows would keep the boundary busy for mods gone.
    #[test]
    fn disabling_the_interface_mods_empties_the_rows() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = boot(dir.path(), linked(2, true), &ids(2, true));
        tick(&mut mods);
        assert_eq!(listing(&mods), ["fares", "user"]);
        mods.disable_live_in(&World, "fares", &mut Vec::new()).expect("the provider goes off");
        assert_eq!(mods.load_order().len(), 2, "the user went off with its provider");
        tick(&mut mods);
        assert!(listing(&mods).is_empty(), "{:?}", listing(&mods));
        assert_eq!(steady_cost(&mut mods), 0);
    }

    /// Behaviour: a user reloaded live (a new load under a new key) keeps getting the provider's messages.
    /// Why: W62: a live reload replaces the load in the order, so the rows must name the new load.
    #[test]
    fn a_user_reloaded_live_keeps_its_messages() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = boot(dir.path(), linked(2, true), &ids(2, true));
        tick(&mut mods);
        assert_eq!(tick(&mut mods), ["user 1"]);
        let old = mods.key_of("user").expect("loaded");
        let new = mods.reload_live_in(&World, "user", &mut Vec::new()).expect("the user reloads");
        assert_ne!(old, new, "a reload is a new load");
        tick(&mut mods);
        assert_eq!(listing(&mods), ["fares", "user"]);
        assert_eq!(mods.session.interfaces.listing(), [mods.key_of("fares").expect("loaded"), new]);
        assert_eq!(tick(&mut mods), ["user 1"]);
    }

    /// Behaviour: a scope change leaves the load order, the rows and the delivery as they were, and the next steady
    /// tick looks at the same two loads.
    /// Why: W62: the screen decides which frame, input and UI hooks run, never which mods list an interface.
    #[test]
    fn a_scope_change_keeps_the_rows_and_the_delivery() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mut mods = boot(dir.path(), linked(2, true), &ids(2, true));
        assert_eq!(steady_cost(&mut mods), 2);
        mods.set_scope(Scope::Region);
        assert_eq!(steady_cost(&mut mods), 2);
        assert_eq!(listing(&mods), ["fares", "user"]);
        assert_eq!(tick(&mut mods), ["user 1"]);
        mods.set_scope(Scope::City);
        assert_eq!(tick(&mut mods), ["user 1"]);
    }
}
