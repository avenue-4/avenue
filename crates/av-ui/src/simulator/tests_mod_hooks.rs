use std::path::Path;
use std::sync::Mutex;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline, site};
use avenue_mod_api::{API, Date, Hook, Hooks, Money, MonthEvent, NativeMod, ObjRef, Registrar, SimHost, TickEvent};

use super::*;
use av_iface::prelude::ctx;
use std::cell::Cell;

struct Ms2;
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        true
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        true
    }
    fn add_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn remove_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        true
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        true
    }
    fn on_tick(&self, _: u32) -> bool {
        true
    }
    fn get_message_queue_size(&self) -> u32 {
        0
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {}
}

/// Every line the recorders saw, with the name of the mod (load order checks). A native mod is made by a plain
/// `fn`, so the shared log is a static; the tests hold `SIM_GLOBALS`, so only one runs at a time.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn seen() -> Vec<String> {
    SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

fn clear_seen() {
    SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

/// Records the months and ticks it sees; `N` picks its name.
struct Recorder<const N: usize>;

impl<const N: usize> Recorder<N> {
    const NAME: &'static str = ["first", "second"][N];
    fn push(line: String) {
        SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
    }
}

impl<const N: usize> Hooks for Recorder<N> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::Month);
    }
    fn tick(&self, _host: &mut dyn SimHost, e: &mut TickEvent) {
        Self::push(format!("{} tick {}", Self::NAME, e.date.day_number));
    }
    fn month(&self, _host: &mut dyn SimHost, e: &mut MonthEvent) {
        let d = e.date;
        Self::push(format!("{} month {}/{} {}", Self::NAME, d.month, d.year, d.day_number));
    }
}

fn recorder<const N: usize>() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Recorder::<N>) } }
}

const FIRST: &str = "id = \"first\"\nname = \"First\"\nversion = \"0.1.0\"\nauthors = [\"t\"]\ndescription = \"records\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";
const SECOND: &str = "id = \"second\"\nname = \"Second\"\nversion = \"0.1.0\"\nauthors = [\"t\"]\ndescription = \"records\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";
const MONTHLY: &str = "id = \"monthly_report\"\nname = \"Monthly Report\"\nversion = \"0.1.0\"\nauthors = [\"sc4port\"]\ndescription = \"Writes one line to the log for each simulated month.\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";

/// A world with nothing in it: the hooks under test only read the event.
struct NoWorld;

impl WorldView for NoWorld {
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
        (0, 0)
    }
    fn zone_at(&self, _cell: avenue_mod_api::CellXZ) -> Option<avenue_mod_api::ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

/// Boots the linked mods with `on` enabled and trusted (what a previous run's Mods screen saved) and installs
/// the session on this thread (`av_mods::site::install`, as the game's start does).
fn install(dir: &Path, linked: Vec<Linked>, on: &[&str]) {
    let paths = ModPaths { mods_dir: dir.join("Mods"), settings_dir: dir.join("Settings") };
    std::fs::create_dir_all(&paths.mods_dir).unwrap();
    std::fs::create_dir_all(&paths.settings_dir).unwrap();
    let mut choices = Choices::default();
    for id in on {
        choices.set_enabled(ModId::new(*id).unwrap(), true);
        choices.set_trusted(format!("{id}@0.1.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    site::install(site::Session { mods, world: Box::new(NoWorld) });
}

/// `days` passes of `SimulateTimePassage` on an empty simulator (no agents, and every clock read a
/// second later than the last, past the day threshold: one day per pass), then the date and
/// interval state.
fn run(days: u32) -> (u32, ([u32; 11], [u8; 11], u32)) {
    ::av_lib::limit_timer::reset_limit_timer_coeffs();
    let now = Rc::new(Cell::new(1000u32));
    av_win::rz::set_clock(Some(Rc::new(move || {
        now.set(now.get() + 1000);
        now.get()
    })));
    ctx().set_ms2(Some(Rc::new(Ms2)));
    let sim = Simulator::new();
    // As Init/DoSetSimSpeed do: a stopped timer reads 0 and the day never passes in mode 4.
    sim.day_timer.restart();
    sim.set_message_server(Some(Rc::new(Ms2)));
    for _ in 0..days {
        sim.simulate_time_passage();
        sim.simulate_agents();
    }
    let out = (sim.date.day_number(), sim.interval_state());
    ctx().set_ms2(None);
    av_win::rz::set_clock(None);
    out
}

/// The months of the original over `days` (from the date the simulator starts at).
fn months_in(days: u32) -> Vec<(u32, u32)> {
    let start = run(0).0;
    (1..=days)
        .map(|i| JulianDate::from_jday(start + i))
        .filter(|d| d.day_of_month() == 1)
        .map(|d| (d.month(), d.year()))
        .collect()
}

/// Behaviour: with no mod loaded no hook is called, and a mod that only watches leaves the simulator's state as
/// it was. Why: the Month site sits after the interval-6 message of `SimulateTimePassage` and is a notice, not a
/// change (docs/ARCHITECTURE.md, "Mods"); `site::month` returns at once while no mod is loaded.
#[test]
fn without_mods_nothing_is_called_and_with_a_passive_mod_the_run_is_the_same() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    site::uninstall();
    clear_seen();
    let plain = run(70);
    assert!(seen().is_empty(), "no mod loaded: no call");
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), vec![Linked { manifest: FIRST, entry: recorder::<0>, locales: &[] }], &["first"]);
    assert!(site::active());
    let watched = run(70);
    site::uninstall();
    assert_eq!(plain, watched);
    let all = seen();
    let months: Vec<String> = all.iter().filter(|l| l.contains("month")).cloned().collect();
    let expected = months_in(70);
    assert_ne!(expected, [] as [(u32, u32); 0]);
    assert_eq!(months.len(), expected.len(), "{months:?}");
    for (line, (m, y)) in months.iter().zip(&expected) {
        assert!(line.starts_with(&format!("first month {m}/{y} ")), "{line}");
    }
    // simulate_time_passage alone does not tick the mods: Hook::Tick is OnTick's, after SimulateAgents.
    assert!(all.iter().all(|l| !l.contains("tick")));
}

/// Behaviour: the Tick hook runs after each unpaused pass, in load order, and not while paused.
/// Why: the Tick site is in `OnTick` after the simulation passes, which a pause skips.
#[test]
fn on_tick_runs_after_each_unpaused_pass_in_load_order() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    clear_seen();
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        vec![
            Linked { manifest: FIRST, entry: recorder::<0>, locales: &[] },
            Linked { manifest: SECOND, entry: recorder::<1>, locales: &[] },
        ],
        &["first", "second"],
    );
    ::av_lib::limit_timer::reset_limit_timer_coeffs();
    let now = Rc::new(Cell::new(1000u32));
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || {
        n.set(n.get() + 1);
        n.get()
    })));
    set_perf_clock(Some(PerfClock {
        counter: Rc::new(|| 1_000_000_000),
        frequency: Rc::new(|| 1_000_000_000),
        mach_time: Rc::new(|| 1_000_000_000),
    }));
    ctx().set_ms2(Some(Rc::new(Ms2)));
    let sim = Simulator::new();
    sim.put_initialized(true);
    sim.put_pause_count(1);
    sim.on_tick(0);
    assert!(seen().is_empty(), "paused: no tick");
    sim.put_pause_count(0);
    sim.on_tick(0);
    site::uninstall();
    ctx().set_ms2(None);
    av_win::rz::set_clock(None);
    set_perf_clock(None);
    let lines: Vec<String> = seen().into_iter().filter(|l| l.contains("tick")).collect();
    assert!(lines.len() >= 2 && lines.len().is_multiple_of(2), "{lines:?}");
    for pair in lines.chunks(2) {
        assert!(pair[0].starts_with("first tick") && pair[1].starts_with("second tick"), "{pair:?}");
    }
}

/// Behaviour: the example mod writes one log line per simulated month of a headless run.
/// Why: `Hook::Month` fires on the first of each month, where the original posts interval message 6.
#[test]
fn the_example_mod_logs_each_month_of_a_headless_run() {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    install(
        dir.path(),
        vec![Linked { manifest: MONTHLY, entry: monthly_report::mod_entry, locales: &[] }],
        &["monthly_report"],
    );
    run(70);
    let session = site::uninstall().expect("session installed");
    let expected: Vec<String> = months_in(70).iter().map(|(m, y)| format!("Month {m}/{y}")).collect();
    let got: Vec<String> = session.mods.log_lines("monthly_report").iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(got, expected);
}
