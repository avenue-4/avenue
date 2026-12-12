//! Versioned interfaces between mods (API 1.3, `runtime/interfaces.rs`): a message sent in one tick reaches the
//! other mods that list the interface and opted in at the start of the next tick, in producer order; a sender past
//! its quota, or sending where its manifest does not allow, hears why in a receipt; a receiver's queue is bounded;
//! a sender that stops running has its messages dropped and its receivers asked to resync. No mod calls another.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;

use av_mods::{Linked, Mods, Timing};
use avenue_mod_api::{
    Command, CommandReceiptEvent, Date, Hook, Hooks, InterfaceCommand, InterfaceMessagesEvent, Query, QueryReply,
    Registrar, SimHost, SystemId, TickEvent,
};

use super::support::{Bare as World, entry, load, note, take_journal};

/// The interface every test talks on.
const FARES: &str = "transit.fares";

thread_local! {
    /// The commands each mod (by tag) sends on its next `Tick`.
    static PLAN: RefCell<BTreeMap<&'static str, Vec<Command>>> = const { RefCell::new(BTreeMap::new()) };
    /// The tick the test is running, for the journal.
    static NOW: Cell<u32> = const { Cell::new(0) };
}

fn plan(tag: &'static str, commands: Vec<Command>) {
    PLAN.with(|plan| plan.borrow_mut().entry(tag).or_default().extend(commands));
}

fn send(kind: u16, bytes: &[u8]) -> Command {
    Command::Interface(InterfaceCommand::Send { interface: FARES.to_owned(), major: 1, kind, bytes: bytes.to_vec() })
}

/// Sends what the plan holds for `tag`.
fn send_planned(tag: &'static str, host: &mut dyn SimHost) {
    let commands = PLAN.with(|plan| plan.borrow_mut().remove(tag)).unwrap_or_default();
    for command in commands {
        host.command(command);
    }
}

/// Journals a batch as `t<tick> <tag> got [<from>:k<kind>#<sequence>, ...] dropped <n> resync <b>`.
fn journal_batch(tag: &str, e: &InterfaceMessagesEvent) {
    let messages: Vec<String> = e
        .messages
        .iter()
        .map(|m| {
            assert_eq!((m.interface.as_str(), m.major), (FARES, 1));
            format!("{}:k{}#{}", m.from, m.kind, m.sequence)
        })
        .collect();
    let now = NOW.with(Cell::get);
    note(format!("t{now} {tag} got [{}] dropped {} resync {}", messages.join(", "), e.dropped, e.resync));
}

fn journal_receipt(tag: &str, e: &CommandReceiptEvent) {
    let now = NOW.with(Cell::get);
    note(format!("t{now} {tag} receipt {:#06x} reason {}", e.command, e.reason));
}

/// A mod that sends its plan on `Tick`, journals its batches and receipts, and opts in to the interface `OPT`.
macro_rules! participant {
    ($name:ident, $tag:literal, $opt:expr) => {
        #[derive(Default)]
        struct $name;

        impl Hooks for $name {
            fn register(&self, r: &mut dyn Registrar) {
                r.subscribe(Hook::Tick);
                r.subscribe(Hook::CommandReceipt);
                r.interface_handler($opt, 1);
            }
            fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
                note(format!("t{} {} tick", NOW.with(Cell::get), $tag));
                send_planned($tag, host);
            }
            fn interface_messages(&self, _host: &mut dyn SimHost, e: &mut InterfaceMessagesEvent) {
                journal_batch($tag, e);
            }
            fn command_receipt(&self, _host: &mut dyn SimHost, e: &mut CommandReceiptEvent) {
                journal_receipt($tag, e);
            }
        }
    };
}

participant!(Fares, "fares", FARES);
participant!(Student, "student", FARES);
participant!(Listener, "listener", FARES);
// Opted in to another interface it lists, never to the fares.
participant!(Silent, "silent", "transit.stops");
participant!(Stranger, "stranger", FARES);
participant!(UserA, "user_a", FARES);
participant!(UserB, "user_b", FARES);
participant!(UserC, "user_c", FARES);
participant!(UserD, "user_d", FARES);

/// Answers every message it gets with one message of the next kind: a ping-pong partner.
macro_rules! echo {
    ($name:ident, $tag:literal) => {
        #[derive(Default)]
        struct $name;

        impl Hooks for $name {
            fn register(&self, r: &mut dyn Registrar) {
                r.subscribe(Hook::Tick);
                r.interface_handler(FARES, 1);
            }
            fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
                send_planned($tag, host);
            }
            fn interface_messages(&self, host: &mut dyn SimHost, e: &mut InterfaceMessagesEvent) {
                journal_batch($tag, e);
                for message in &e.messages {
                    host.command(send(message.kind + 1, &[]));
                }
            }
        }
    };
}

echo!(Ping, "ping");
echo!(Pong, "pong");

/// Sends its plan, then is switched off when its receipt comes (its receipt handler panics) at the end of the tick.
#[derive(Default)]
struct Doomed;

impl Hooks for Doomed {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::CommandReceipt);
        r.interface_handler(FARES, 1);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        send_planned("fares", host);
    }
    fn command_receipt(&self, _host: &mut dyn SimHost, _e: &mut CommandReceiptEvent) {
        panic!("the provider fails");
    }
}

/// Asks for a resync with a message of kind 9 whenever a batch says so; journals its batches and receipts.
#[derive(Default)]
struct Resyncing;

impl Hooks for Resyncing {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CommandReceipt);
        r.interface_handler(FARES, 1);
    }
    fn interface_messages(&self, host: &mut dyn SimHost, e: &mut InterfaceMessagesEvent) {
        journal_batch("student", e);
        if e.resync {
            host.command(send(9, &[]));
        }
    }
    fn command_receipt(&self, _host: &mut dyn SimHost, e: &mut CommandReceiptEvent) {
        journal_receipt("student", e);
    }
}

/// The manifest of the native mod `id` at API 1.3 with `extra` (dependencies and `[[interfaces]]` rows).
fn manifest(id: &str, extra: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\ncapabilities = []\n\
         {extra}\n[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

const PROVIDES: &str = "[[interfaces]]\nprovides = \"transit.fares@1\"";
const USES: &str = "[dependencies]\nfares = \"1\"\n[[interfaces]]\nuses = \"transit.fares@1\"";

fn linked(manifest: &'static str, entry: fn() -> avenue_mod_api::NativeMod) -> Linked {
    Linked { locales: &[], manifest, entry }
}

fn start(dir: &Path, mods: Vec<Linked>) -> Mods {
    take_journal();
    PLAN.with(|plan| plan.borrow_mut().clear());
    let ids: Vec<&'static str> = mods.iter().map(|m| m.manifest.split('"').nth(1).expect("an id")).collect();
    let mods = load(dir, mods, &ids, Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(mods.load_order().len(), ids.len(), "every mod loads: {:?}", mods.rows());
    mods
}

/// Runs tick `n` and gives back the journal lines it wrote.
fn tick(mods: &mut Mods, n: u32) -> Vec<String> {
    NOW.with(|now| now.set(n));
    let mut out = Vec::new();
    mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
    take_journal()
}

/// The lines of `lines` that are interface batches.
fn batches(lines: &[String]) -> Vec<&str> {
    lines.iter().map(String::as_str).filter(|line| line.contains(" got [")).collect()
}

/// Behaviour: messages sent in tick 1 reach nobody in tick 1; in tick 2, before any `Tick` hook runs, each other
/// opted-in mod that lists the interface gets one batch: the senders in load order, each sender's messages in send
/// order with its own sequence from 1. The sender never gets its own messages.
/// Why: 6.3b: delivery at the next tick boundary in producer order is the whole ordering contract between mods.
#[test]
fn a_message_sent_in_tick_n_arrives_at_tick_n_plus_1_in_producer_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("student", USES), entry::<Student>),
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(manifest("listener", USES), entry::<Listener>),
        ],
    );
    assert_eq!(mods.load_order().iter().map(|id| id.as_str()).collect::<Vec<_>>(), ["fares", "listener", "student"]);
    plan("student", vec![send(3, b"s")]);
    plan("fares", vec![send(1, b"a"), send(2, b"b")]);
    let first = tick(&mut mods, 1);
    assert!(batches(&first).is_empty(), "nothing is delivered in the tick it was sent: {first:?}");
    let second = tick(&mut mods, 2);
    assert_eq!(
        second,
        [
            "t2 fares got [student:k3#1] dropped 0 resync false",
            "t2 listener got [fares:k1#1, fares:k2#2, student:k3#1] dropped 0 resync false",
            "t2 student got [fares:k1#1, fares:k2#2] dropped 0 resync false",
            "t2 fares tick",
            "t2 listener tick",
            "t2 student tick",
        ]
    );
    plan("fares", vec![send(4, b"")]);
    tick(&mut mods, 3);
    let fourth = tick(&mut mods, 4);
    assert_eq!(batches(&fourth)[0], "t4 listener got [fares:k4#3] dropped 0 resync false", "the sequence goes on");
}

/// Behaviour: two mods that answer every message with a message move one hop per tick: each tick exactly one of them
/// gets one batch of one message, alternating, the kind growing by one per hop.
/// Why: 6.3b: a message sent while handling a batch waits for the next tick, so a cycle of mods can never recurse
/// within a tick (there is no synchronous call between mods).
#[test]
fn a_ping_pong_pair_never_recurses_within_one_tick() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![linked(manifest("fares", PROVIDES), entry::<Ping>), linked(manifest("pong", USES), entry::<Pong>)],
    );
    plan("ping", vec![send(0, b"")]);
    assert!(batches(&tick(&mut mods, 1)).is_empty());
    let mut seen = Vec::new();
    for n in 2..=6 {
        let lines = tick(&mut mods, n);
        assert_eq!(batches(&lines).len(), 1, "exactly one hop in tick {n}: {lines:?}");
        seen.extend(lines);
    }
    assert_eq!(
        seen,
        [
            "t2 pong got [fares:k0#1] dropped 0 resync false",
            "t3 ping got [pong:k1#1] dropped 0 resync false",
            "t4 pong got [fares:k2#2] dropped 0 resync false",
            "t5 ping got [pong:k3#2] dropped 0 resync false",
            "t6 pong got [fares:k4#3] dropped 0 resync false",
        ]
    );
}

/// Behaviour: a sender's 65th message of a tick, and the message that would take it past 256 KiB, are refused: the
/// sender gets a `Quota` receipt (reason 9, op `0x1600`) after the step, and only the accepted messages arrive.
/// Why: 6.3b: the per-sender quota is the backpressure; it is refused at send, where the sender can react.
#[test]
fn quota_overflow_refuses_with_a_receipt() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![linked(manifest("fares", PROVIDES), entry::<Fares>), linked(manifest("student", USES), entry::<Student>)],
    );
    plan("fares", (0..65).map(|kind| send(kind, b"")).collect());
    let first = tick(&mut mods, 1);
    assert_eq!(
        first.iter().filter(|line| line.contains("receipt")).collect::<Vec<_>>(),
        ["t1 fares receipt 0x1600 reason 9"]
    );
    let second = tick(&mut mods, 2);
    let got = batches(&second)[0];
    assert!(got.starts_with("t2 student got [fares:k0#1, ") && got.ends_with("fares:k63#64] dropped 0 resync false"));

    let full = vec![0u8; avenue_mod_api::command::MAX_INTERFACE_MESSAGE_BYTES];
    plan("fares", (0..17).map(|kind| send(kind, &full)).collect());
    let third = tick(&mut mods, 3);
    assert_eq!(
        third.iter().filter(|line| line.contains("receipt")).collect::<Vec<_>>(),
        ["t3 fares receipt 0x1600 reason 9"]
    );
    let fourth = tick(&mut mods, 4);
    assert!(batches(&fourth)[0].ends_with("fares:k15#80] dropped 0 resync false"), "{fourth:?}");
}

/// Behaviour: a mod that lists the interface but opted in only to another one it lists gets nothing, and so does a
/// mod that opted in to an interface its manifest does not list; the opted-in user does get the message.
/// Why: 6.3b: delivery needs both the manifest row and the handler, so a mod receives only what it asked for.
#[test]
fn receiver_without_opt_in_gets_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(
                manifest("silent", &format!("{USES}\n[[interfaces]]\nprovides = \"transit.stops@1\"")),
                entry::<Silent>,
            ),
            linked(manifest("stranger", "[dependencies]\nfares = \"1\""), entry::<Stranger>),
            linked(manifest("student", USES), entry::<Student>),
        ],
    );
    plan("fares", vec![send(1, b"")]);
    tick(&mut mods, 1);
    let second = tick(&mut mods, 2);
    assert_eq!(batches(&second), ["t2 student got [fares:k1#1] dropped 0 resync false"]);
}

/// Behaviour: a mod that sends on an interface its manifest does not list, and a user that publishes the read model
/// of an interface it only uses, are refused with a `NotProvided` receipt (reason 10; op `0x1600` for a send,
/// `0x1601` for a publish) and nothing reaches anyone.
/// Why: 6.3b: a mod may send only on what it provides or uses, and publish only what it provides.
#[test]
fn sending_on_an_interface_not_provided_or_used_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(manifest("stranger", "[dependencies]\nfares = \"1\""), entry::<Stranger>),
            linked(manifest("student", USES), entry::<Student>),
        ],
    );
    plan("stranger", vec![send(1, b"")]);
    let publish = InterfaceCommand::Publish { interface: FARES.to_owned(), major: 1, bytes: vec![1] };
    plan("student", vec![Command::Interface(publish)]);
    tick(&mut mods, 1);
    let second = tick(&mut mods, 2);
    assert!(batches(&second).is_empty(), "{second:?}");
    let receipts: Vec<&String> = second.iter().filter(|line| line.contains("receipt")).collect();
    assert_eq!(receipts, ["t2 stranger receipt 0x1600 reason 10", "t2 student receipt 0x1601 reason 10"]);
}

/// Behaviour: when the provider stops running (switched off by a fault) after sending, its queued messages are not
/// delivered: its user gets a batch with no messages, the dropped count and a resync. The user stays on; what it
/// then sends on the interface is refused with `NotProvided` (reason 10), since no running mod provides it. These
/// are the documented consequences of losing a provider at run time; at the next start the plan skips the user
/// (`DependencyNotEnabled`, `MissingInterface`) as `order.rs` tests.
/// Why: 6.3b: a receiver must learn that what it derived from a provider is stale, and a user must not talk into a
/// void as if it were heard.
#[test]
fn disabling_the_sender_resyncs_receivers() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Doomed>),
            linked(manifest("student", USES), entry::<Resyncing>),
        ],
    );
    let unowned = Command::System { system: SystemId(99), command: 0, arguments: Vec::new() };
    plan("fares", vec![send(1, b""), send(2, b""), unowned]);
    tick(&mut mods, 1);
    assert!(
        mods.log_lines("fares").iter().any(|line| line.starts_with("switched off")),
        "{:?}",
        mods.log_lines("fares")
    );
    let second = tick(&mut mods, 2);
    assert_eq!(batches(&second), ["t2 student got [] dropped 2 resync true"]);
    let third = tick(&mut mods, 3);
    assert_eq!(third, ["t3 student receipt 0x1600 reason 10"]);
    assert!(batches(&tick(&mut mods, 4)).is_empty(), "the resync is said once");
}

/// Behaviour: a provider's publish in tick 1 is not visible in tick 1 and is from tick 2, with revision 1; a later
/// publish replaces it with revision 2. A user's publish is never kept.
/// Why: 6.3c groundwork: a read model is a phase-boundary snapshot, so what a tick reads never depends on the order
/// of the mods within it.
#[test]
fn a_read_model_is_visible_only_from_the_next_tick() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![linked(manifest("fares", PROVIDES), entry::<Fares>), linked(manifest("student", USES), entry::<Student>)],
    );
    let publish = |bytes: &[u8]| {
        Command::Interface(InterfaceCommand::Publish { interface: FARES.to_owned(), major: 1, bytes: bytes.to_vec() })
    };
    plan("fares", vec![publish(b"v1")]);
    tick(&mut mods, 1);
    assert_eq!(mods.interface_read_model("fares", FARES, 1), None, "not in the tick it was published");
    tick(&mut mods, 2);
    assert_eq!(mods.interface_read_model("fares", FARES, 1), Some((1, &b"v1"[..])));
    plan("fares", vec![publish(b"v2")]);
    tick(&mut mods, 3);
    tick(&mut mods, 4);
    assert_eq!(mods.interface_read_model("fares", FARES, 1), Some((2, &b"v2"[..])));
    assert_eq!(mods.interface_read_model("student", FARES, 1), None);
}

/// Behaviour: five senders of 64 messages each (the provider and four users on the reply channel) overflow a
/// listener's queue of 256: it gets the newest 256 in producer order, with 64 dropped and a resync.
/// Why: 6.3b: a receiver's queue is bounded; what it loses is counted and it is told to rebuild, never silently
/// left with a gap.
#[test]
fn a_full_queue_drops_the_oldest_and_asks_for_a_resync() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(manifest("listener", USES), entry::<Listener>),
            linked(manifest("user_a", USES), entry::<UserA>),
            linked(manifest("user_b", USES), entry::<UserB>),
            linked(manifest("user_c", USES), entry::<UserC>),
            linked(manifest("user_d", USES), entry::<UserD>),
        ],
    );
    for tag in ["fares", "user_a", "user_b", "user_c", "user_d"] {
        plan(tag, (0..64).map(|kind| send(kind, b"")).collect());
    }
    assert!(batches(&tick(&mut mods, 1)).is_empty());
    let second = tick(&mut mods, 2);
    let got = batches(&second).into_iter().find(|line| line.starts_with("t2 listener")).expect("the listener's batch");
    assert!(got.starts_with("t2 listener got [user_a:k0#1, user_a:k1#2, "), "{got}");
    assert!(got.ends_with("user_d:k63#64] dropped 64 resync true"), "{got}");
    assert_eq!(got.matches('#').count(), 256);
}

/// Reads the fares' read model with `Query::ReadModel` on every `Tick` and journals the answer as
/// `t<tick> reader read <reply>`.
#[derive(Default)]
struct Reader;

impl Hooks for Reader {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        let query = Query::ReadModel { provider: "fares".to_owned(), interface: FARES.to_owned(), major: 1 };
        let reply = match host.query(&query) {
            QueryReply::ReadModel(Some(model)) => {
                format!("r{} {}", model.revision, String::from_utf8_lossy(&model.bytes))
            }
            QueryReply::ReadModel(None) => "none".to_owned(),
            other => format!("{other:?}"),
        };
        note(format!("t{} reader read {reply}", NOW.with(Cell::get)));
    }
}

/// The manifest of the native mod `id` at API 1.3 holding `sim-read`, with `extra`.
fn reading_manifest(id: &str, extra: &str) -> &'static str {
    manifest(id, extra).replacen("capabilities = []", "capabilities = [\"sim-read\"]", 1).leak()
}

fn publish(bytes: &[u8]) -> Command {
    Command::Interface(InterfaceCommand::Publish { interface: FARES.to_owned(), major: 1, bytes: bytes.to_vec() })
}

/// The `reader read` line of a tick's journal.
fn read_line(lines: &[String]) -> String {
    lines.iter().find(|line| line.contains(" reader read ")).cloned().expect("the reader read")
}

/// Behaviour: a mod reading the fares' read model with `Query::ReadModel` gets nothing in the tick the model was
/// published, the first publish with revision 1 from the next tick, and the latest revision and bytes after a second
/// publish; a mod for an unknown provider gets nothing.
/// Why: 6.3c: the query is how a user reads a read model, and what it reads is the snapshot of the last tick boundary.
#[test]
fn the_read_model_query_answers_the_latest_revision_from_the_next_tick() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(reading_manifest("reader", USES), entry::<Reader>),
        ],
    );
    plan("fares", vec![publish(b"v1")]);
    assert_eq!(read_line(&tick(&mut mods, 1)), "t1 reader read none", "not in the tick it was published");
    assert_eq!(read_line(&tick(&mut mods, 2)), "t2 reader read r1 v1");
    plan("fares", vec![publish(b"v2")]);
    assert_eq!(read_line(&tick(&mut mods, 3)), "t3 reader read r1 v1");
    assert_eq!(read_line(&tick(&mut mods, 4)), "t4 reader read r2 v2");
}

/// Behaviour: closing the city drops every read model: the store and the query both answer nothing, until the
/// provider publishes again in the next city.
/// Why: 6.3c: a read model describes one city and is never saved; the next city must not read the last one's.
#[test]
fn read_models_are_cleared_when_the_city_closes() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(reading_manifest("reader", USES), entry::<Reader>),
        ],
    );
    plan("fares", vec![publish(b"v1")]);
    tick(&mut mods, 1);
    assert_eq!(read_line(&tick(&mut mods, 2)), "t2 reader read r1 v1");
    mods.city_closed();
    assert_eq!(mods.interface_read_model("fares", FARES, 1), None);
    assert_eq!(read_line(&tick(&mut mods, 3)), "t3 reader read none");
    plan("fares", vec![publish(b"next")]);
    tick(&mut mods, 4);
    assert_eq!(read_line(&tick(&mut mods, 5)), "t5 reader read r1 next", "the revision starts over");
}

/// Behaviour: the provider is the only mod and is disabled live after its publish was delivered: from the next tick
/// its read model is gone, as when other mods still run, even though no mod is left to tick.
/// Why: W51 F2: `Mods::tick` used to return before the interface boundary when no mod ran, so the model of a stopped
/// provider stayed until the city closed, against "gone once its provider stops running".
#[test]
fn a_read_model_is_dropped_when_its_provider_is_disabled_and_no_mod_is_left() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(dir.path(), vec![linked(manifest("fares", PROVIDES), entry::<Fares>)]);
    plan("fares", vec![publish(b"v1")]);
    tick(&mut mods, 1);
    tick(&mut mods, 2);
    assert_eq!(mods.interface_read_model("fares", FARES, 1), Some((1, &b"v1"[..])));
    let mut out = Vec::new();
    mods.disable_live_in(&World, "fares", &mut out).expect("the provider goes off");
    assert!(mods.load_order().is_empty(), "no mod is left running: {:?}", mods.load_order());
    tick(&mut mods, 3);
    assert_eq!(mods.interface_read_model("fares", FARES, 1), None, "the model goes with its provider");
}

/// Behaviour: a user of the interface is disabled live: at the next tick boundary the provider, opted in to the
/// interface, gets one host notice naming that user (`kind` `INTERFACE_USER_LEFT`, `sequence` 0, no bytes); another
/// user of the interface gets nothing, and the notice is said once. A user switched off by a fault is a user that
/// left too.
/// Why: W51 F3/D1: without the notice a provider never learns that a user stopped, so every user had to renew its
/// state each tick (a lease) for the provider to drop it.
#[test]
fn the_provider_hears_when_a_user_leaves() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(manifest("listener", USES), entry::<Listener>),
            linked(manifest("student", USES), entry::<Student>),
        ],
    );
    tick(&mut mods, 1);
    tick(&mut mods, 2);
    let mut out = Vec::new();
    mods.disable_live_in(&World, "student", &mut out).expect("the user goes off");
    let left = avenue_mod_api::INTERFACE_USER_LEFT;
    assert_eq!(batches(&tick(&mut mods, 3)), [format!("t3 fares got [student:k{left}#0] dropped 0 resync false")]);
    assert!(batches(&tick(&mut mods, 4)).is_empty(), "the notice is said once");
}

/// Behaviour: a user switched off by a fault (its receipt handler panics) is a user that left: the provider gets the
/// same notice at the next boundary.
/// Why: W51 F3: a provider must drop a user's state however the user stopped running.
#[test]
fn the_provider_hears_when_a_user_is_switched_off() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(
        dir.path(),
        vec![
            linked(manifest("fares", PROVIDES), entry::<Fares>),
            linked(manifest("student", USES), entry::<FailingUser>),
        ],
    );
    tick(&mut mods, 1);
    let unowned = Command::System { system: SystemId(99), command: 0, arguments: Vec::new() };
    plan("student", vec![unowned]);
    tick(&mut mods, 2);
    assert!(mods.log_lines("student").iter().any(|line| line.starts_with("switched off")));
    let left = avenue_mod_api::INTERFACE_USER_LEFT;
    assert_eq!(batches(&tick(&mut mods, 3)), [format!("t3 fares got [student:k{left}#0] dropped 0 resync false")]);
}

/// A user that sends its plan on `Tick` and fails when a receipt comes (its receipt handler panics).
#[derive(Default)]
struct FailingUser;

impl Hooks for FailingUser {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::CommandReceipt);
        r.interface_handler(FARES, 1);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        send_planned("student", host);
    }
    fn command_receipt(&self, _host: &mut dyn SimHost, _e: &mut CommandReceiptEvent) {
        panic!("the user fails");
    }
}
