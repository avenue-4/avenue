//! Fixtures shared by the integration tests of the sites, Parts, dispatch loops and live changes: native manifests,
//! a loader with chosen mods on, a world that records what it is handed, and a per-thread journal the native mods
//! of a test write to (their hooks hold no state of the test).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Order, Timing, WorldView, run_inline};
use avenue_mod_api::{API, CellXZ, Command, Date, EconomyCommand, Hooks, Money, NativeMod, ObjRef, Scope, ZoneType};

/// Every capability a code mod may list.
pub(crate) const ALL_CAPABILITIES: &str = "[\"funds\", \"traffic\", \"render-hints\", \"persistence\", \"camera\", \
                                           \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \
                                           \"disasters\", \"audio\", \"ui\", \"input\"]";

/// The manifest of the native mod `id` at version 1.0.0; `extra` goes before `[native]` (dependencies, load order).
/// Leaked, as `Linked` holds a `&'static str`.
pub(crate) fn native(id: &str, capabilities: &str, extra: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
         capabilities = {capabilities}\n{extra}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

/// The entry of a native mod of type `H`.
pub(crate) fn entry<H: Hooks + Default + 'static>() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } }
}

pub(crate) fn paths(dir: &Path) -> ModPaths {
    ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") }
}

/// Loads the linked mods with the ones in `enabled` on; every linked mod is trusted.
pub(crate) fn load(dir: &Path, linked: Vec<Linked>, enabled: &[&str], timing: Timing) -> Mods {
    let ids: Vec<&'static str> = linked.iter().map(|linked| id_of(linked.manifest)).collect();
    load_trusting(dir, linked, enabled, &ids, timing)
}

/// Loads the linked mods (and any package already in the mods folder) with the ones in `enabled` on and only the
/// ones in `trusted` trusted, at version 1.0.0.
pub(crate) fn load_trusting(
    dir: &Path,
    linked: Vec<Linked>,
    enabled: &[&str],
    trusted: &[&str],
    timing: Timing,
) -> Mods {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for id in enabled {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
    }
    for id in trusted {
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn: run_inline() })
}

/// The id a manifest written by [`native`] starts with.
fn id_of(manifest: &'static str) -> &'static str {
    manifest.split('"').nth(1).expect("the manifest starts with the id")
}

/// A world that records the commands it was handed (with their mod), and may refuse them, say a screen and a pause.
#[derive(Default)]
pub(crate) struct Recorder {
    pub applied: Rc<RefCell<Vec<(String, Command)>>>,
    /// When set, every command is refused with this reason.
    pub refuse: Option<&'static str>,
    pub scope: Scope,
    pub paused: bool,
}

impl WorldView for Recorder {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(1_000)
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
    fn scope(&self) -> Scope {
        self.scope
    }
    fn paused(&self) -> bool {
        self.paused
    }
    fn apply_command(&self, owner: &str, command: &Command) -> Result<(), String> {
        if let Some(why) = self.refuse {
            return Err(why.to_owned());
        }
        self.applied.borrow_mut().push((owner.to_owned(), command.clone()));
        Ok(())
    }
}

/// A world that answers only what `WorldView` requires; every other read and every command takes the default.
pub(crate) struct Bare;

impl WorldView for Bare {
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

pub(crate) fn deposit(amount: i64) -> Command {
    Command::Economy(EconomyCommand::Deposit(Money(amount)))
}

/// The orders as (mod, command), in order.
pub(crate) fn orders(out: &[Order]) -> Vec<(&str, &Command)> {
    out.iter().map(|order| (order.owner.as_str(), &order.command)).collect()
}

thread_local! {
    static JOURNAL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Writes one line to this thread's journal.
pub(crate) fn note(line: impl Into<String>) {
    JOURNAL.with(|journal| journal.borrow_mut().push(line.into()));
}

/// Takes this thread's journal, leaving it empty. A test calls it first, to start clean.
pub(crate) fn take_journal() -> Vec<String> {
    JOURNAL.with(|journal| std::mem::take(&mut *journal.borrow_mut()))
}
