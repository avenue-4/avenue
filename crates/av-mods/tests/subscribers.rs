//! The subscriber index: a dispatch walks only the loads that listen to its hook or decision site, in load order,
//! and the lists follow every change of the running set (a live enable, disable or reload, a mod switched off by a
//! failure, a scope change). The counts come from `Mods::dispatch_counters`.

use av_mods::site::{self, Session};
use av_mods::{Linked, ModStatus, Mods, RunState, Timing};
use avenue_mod_api::{
    CellXZ, Date, DecisionSite, Edge, EdgeDensityEvent, Flow, Hook, Hooks, KeyEvent, MonthEvent, Registrar, Scope,
    SimHost, SimView, TickEvent,
};

use crate::site::ONE_AT_A_TIME;
use crate::support::{ALL_CAPABILITIES, Bare, entry, load, native};

/// Listens to `Month` only: a package that is loaded and running but idle for every hot hook.
#[derive(Default)]
struct Idle;
impl Hooks for Idle {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

/// Listens to `Month`, `Tick` and `EdgeDensity`, and declines every density.
#[derive(Default)]
struct Listener;
impl Hooks for Listener {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::EdgeDensity);
    }
    fn tick(&self, _host: &mut dyn SimHost, _e: &mut TickEvent) {}
    fn edge_density(&self, _view: &dyn SimView, _e: &EdgeDensityEvent) -> Option<f32> {
        None
    }
}

/// Answers every density with `N`.
#[derive(Default)]
struct Answer<const N: u8>;
impl<const N: u8> Hooks for Answer<N> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
    }
    fn edge_density(&self, _view: &dyn SimView, _e: &EdgeDensityEvent) -> Option<f32> {
        Some(f32::from(N))
    }
}

/// Panics on every density.
#[derive(Default)]
struct Boom;
impl Hooks for Boom {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
    }
    fn edge_density(&self, _view: &dyn SimView, _e: &EdgeDensityEvent) -> Option<f32> {
        panic!("boom")
    }
}

/// Listens to `Key` (a scoped hook) and lets every key through.
#[derive(Default)]
struct Keys;
impl Hooks for Keys {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Key);
    }
    fn key(&self, _host: &mut dyn SimHost, _e: &mut KeyEvent) -> Flow {
        Flow::Continue
    }
}

/// Answers the cursor decision with the answer it got plus one.
#[derive(Default)]
struct Cursor;
impl Hooks for Cursor {
    fn register(&self, r: &mut dyn Registrar) {
        r.decide(&[DecisionSite::CursorType]);
    }
    fn decide(&self, _site: DecisionSite, _args: [i64; 4], current: i64) -> i64 {
        current + 1
    }
}

/// Asks the density site again from inside its own density hook: the nested call finds no session and gets the
/// game's default (no answer), so it answers 7 when the default came back.
#[derive(Default)]
struct Reentrant;
impl Hooks for Reentrant {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
    }
    fn edge_density(&self, _view: &dyn SimView, e: &EdgeDensityEvent) -> Option<f32> {
        let inner = site::edge_density(|| e.clone());
        Some(inner.map_or(7.0, |nested| nested + 100.0))
    }
}

fn linked(id: &str, extra: &str, entry: fn() -> avenue_mod_api::NativeMod) -> Linked {
    Linked { locales: &[], manifest: native(id, ALL_CAPABILITIES, extra), entry }
}

/// 99 idle packages (`idle_000` .. `idle_098`) and `extra` after them.
fn idle_and(extra: Vec<Linked>) -> (Vec<Linked>, Vec<&'static str>) {
    let mut all: Vec<Linked> = (0..99).map(|n| linked(&format!("idle_{n:03}"), "", entry::<Idle>)).collect();
    all.extend(extra);
    let ids = all.iter().map(|l| l.manifest.split('"').nth(1).expect("an id")).collect();
    (all, ids)
}

fn density() -> EdgeDensityEvent {
    EdgeDensityEvent { cell: CellXZ { x: 3, z: 4 }, from: Edge::West, to: Edge::East, travel: 1, both: false }
}

fn tick_event() -> TickEvent {
    TickEvent { date: Date::default(), speed: 3 }
}

/// Behaviour: with 99 idle packages and one listener last in load order, a `Tick` and a density visit only the
/// listener, while a `Month`, which all 100 take, visits 100. Why: the cost of a hot hook must not grow with mods
/// that do not listen to it.
#[test]
fn one_listener_among_99_idle_is_the_only_subscriber_visited() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (all, ids) = idle_and(vec![linked("zz_listener", "", entry::<Listener>)]);
    let mut mods = load(dir.path(), all, &ids, Timing::Deterministic);
    assert_eq!(mods.load_order().len(), 100, "{:?}", mods.problems());
    assert_eq!(mods.load_order().last().map(av_mods::ModId::as_str), Some("zz_listener"));
    let mut out = Vec::new();

    mods.reset_dispatch_counters();
    for _ in 0..10 {
        mods.tick(&Bare, &mut tick_event(), 1.0e9, &mut out);
    }
    let ticks = mods.dispatch_counters();
    assert_eq!((ticks.visited, ticks.calls), (10, 10), "{ticks:?}");

    mods.reset_dispatch_counters();
    for _ in 0..16 {
        assert_eq!(mods.edge_density(&Bare, &density()), None);
    }
    let sweep = mods.dispatch_counters();
    assert_eq!((sweep.visited, sweep.calls), (16, 16), "{sweep:?}");

    mods.reset_dispatch_counters();
    mods.month(&Bare, &mut MonthEvent { date: Date::default() }, &mut out);
    let month = mods.dispatch_counters();
    assert_eq!((month.visited, month.calls), (100, 100), "{month:?}");
    assert_eq!(mods.stats("zz_listener").map(|s| s.calls), Some(10 + 16 + 1));
}

/// Behaviour: a mod enabled live lands in its planned place, not at the end, and the first answer is still the
/// first in load order. Why: the index is built from the load order, never from the slots, which differ after a
/// live enable.
#[test]
fn the_index_keeps_load_order_after_a_live_enable() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let all = vec![
        linked("a", "[load]\nafter = [\"b\"]\n", entry::<Answer<1>>),
        linked("b", "[load]\nafter = [\"c\"]\n", entry::<Answer<2>>),
        linked("c", "", entry::<Answer<3>>),
    ];
    let mut mods = load(dir.path(), all, &["a", "b"], Timing::Deterministic);
    assert_eq!(mods.edge_density(&Bare, &density()), Some(2.0));
    mods.enable_live("c").expect("c comes on live");
    let order: Vec<String> = mods.load_order().iter().map(|id| id.as_str().to_owned()).collect();
    assert_eq!(order, ["c", "b", "a"]);
    mods.reset_dispatch_counters();
    assert_eq!(mods.edge_density(&Bare, &density()), Some(3.0));
    assert_eq!(mods.dispatch_counters().visited, 1, "the first answer stops the walk");
}

/// Behaviour: when the first subscriber panics, the next one answers the same call; the panicked mod is switched
/// off and the next call no longer visits it. Why: failover must not cost a call, and a dead mod must leave the
/// list.
#[test]
fn a_failing_first_answer_fails_over_then_leaves_the_index() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let all = vec![linked("a_boom", "", entry::<Boom>), linked("b_answer", "", entry::<Answer<5>>)];
    let mut mods = load(dir.path(), all, &["a_boom", "b_answer"], Timing::Deterministic);
    mods.reset_dispatch_counters();
    assert_eq!(mods.edge_density(&Bare, &density()), Some(5.0));
    assert_eq!(mods.dispatch_counters().visited, 2);
    assert!(matches!(
        mods.rows().into_iter().find(|r| r.id.as_str() == "a_boom").expect("a row").status,
        ModStatus::Loaded(RunState::Disabled(_))
    ));
    mods.reset_dispatch_counters();
    assert_eq!(mods.edge_density(&Bare, &density()), Some(5.0));
    assert_eq!(mods.dispatch_counters().visited, 1, "the switched-off mod left the list");
}

/// Behaviour: a live disable, enable and reload each rebuild the lists: the first answerer is gone, back in front,
/// and still in front under a new key after a reload. Why: a stale list would skip a mod that came back or keep the
/// key of a load that was replaced.
#[test]
fn disable_enable_reload_rebuild_and_old_keys_reach_nothing() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let all = vec![linked("a_first", "", entry::<Answer<1>>), linked("b_second", "", entry::<Answer<2>>)];
    let mut mods = load(dir.path(), all, &["a_first", "b_second"], Timing::Deterministic);
    assert_eq!(mods.edge_density(&Bare, &density()), Some(1.0));

    mods.disable_live("a_first").expect("disabled live");
    mods.reset_dispatch_counters();
    assert_eq!(mods.edge_density(&Bare, &density()), Some(2.0));
    assert_eq!(mods.dispatch_counters().visited, 1);

    mods.enable_live("a_first").expect("enabled live");
    assert_eq!(mods.edge_density(&Bare, &density()), Some(1.0), "the mod enabled again answers first");

    let before = mods.key_of("a_first").expect("loaded");
    mods.reload_live("a_first").expect("reloaded live");
    let after = mods.key_of("a_first").expect("loaded");
    assert_ne!(before, after, "a reload is a new load under a new key");
    mods.reset_dispatch_counters();
    assert_eq!(mods.edge_density(&Bare, &density()), Some(1.0), "the reloaded mod answers first");
    assert_eq!(mods.dispatch_counters().visited, 1);
}

/// Behaviour: a city-only mod's `Key` hook is not visited on the region screen and is again in the city; each scope
/// change still moves the revision by exactly one. Why: the scoped lists follow the screen, and readers that cache on
/// the revision see the same moves as before.
#[test]
fn a_scope_change_rebuilds_the_scoped_lists() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), vec![linked("keys", "", entry::<Keys>)], &["keys"], Timing::Deterministic);
    let key = |scope| KeyEvent { code: 65, modifiers: 0, pressed: true, held: false, repeat: false, scope };
    let mut out = Vec::new();

    let revision = mods.revision();
    mods.set_scope(Scope::Region);
    assert_eq!(mods.revision(), revision + 1);
    mods.reset_dispatch_counters();
    assert_eq!(mods.key(&Bare, &mut key(Scope::Region), &mut out), Flow::Continue);
    assert_eq!(mods.dispatch_counters().visited, 0, "a city-only mod is not walked on the region screen");
    assert_eq!(mods.stats("keys").map(|s| s.calls), Some(0));

    mods.set_scope(Scope::City);
    assert_eq!(mods.revision(), revision + 2);
    mods.reset_dispatch_counters();
    mods.key(&Bare, &mut key(Scope::City), &mut out);
    assert_eq!(mods.dispatch_counters().visited, 1);
    assert_eq!(mods.stats("keys").map(|s| s.calls), Some(1));
}

/// Behaviour: with 99 idle packages, a decision visits only the mod that declared the site and folds its answer.
#[test]
fn a_decision_site_visits_only_its_answerers() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (all, ids) = idle_and(vec![linked("zz_cursor", "", entry::<Cursor>)]);
    let mut mods = load(dir.path(), all, &ids, Timing::Deterministic);
    mods.reset_dispatch_counters();
    assert_eq!(mods.decide(DecisionSite::CursorType, [0; 4], 41), 42);
    let counters = mods.dispatch_counters();
    assert_eq!((counters.visited, counters.decide_calls, counters.calls), (1, 1, 0), "{counters:?}");
}

/// Behaviour: a site asked again from inside a hook gets the game's default, and the outer call still takes the
/// mod's answer and is counted once. Why: the session is taken while a site runs; a nested call must not reach it.
#[test]
fn a_reentrant_site_call_gets_the_default() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    let all = vec![linked("again", "", entry::<Reentrant>)];
    let mods: Mods = load(dir.path(), all, &["again"], Timing::Deterministic);
    site::install(Session { mods, world: Box::new(Bare) });
    site::with_mods(Mods::reset_dispatch_counters);
    assert_eq!(site::edge_density(density), Some(7.0));
    let counters = site::with_mods(|mods| mods.dispatch_counters()).expect("installed");
    assert_eq!((counters.visited, counters.calls), (1, 1), "{counters:?}");
    drop(site::uninstall());
}
