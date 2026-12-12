//! This exists only in Avenue: `avenue_mod_api::Command::RequestAutoSave`.
//!
//! The host hands the request over while the mod is still running and the mod session is taken out, where a save
//! would write no mod record. The request is only noted here, with the mod that made it; [`drain`] saves once the
//! call is over. Several requests before then make one save. A request that makes no save comes back to its mod as a
//! refused `CommandReceipt` with the reason: within [`COOLDOWN`] of the last save (or made during the save itself),
//! saving disabled for the city, or no city open. A deterministic run never saves by itself.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use av_iface::prelude::ctx;
use avenue_mod_api::{Command, ReceiptReason, StorageCommand};

/// The shortest real time between the end of one save made for a mod and the start of the next.
const COOLDOWN: Duration = Duration::from_secs(10);

thread_local! {
    /// The mods that asked for a save since the last drain, each once, in the order they asked.
    static WANTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static LAST_SAVE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Notes `owner`'s request, unless the run is deterministic.
pub(super) fn request(owner: &str, deterministic: bool) {
    if deterministic {
        return;
    }
    WANTED.with_borrow_mut(|wanted| {
        if !wanted.iter().any(|w| w == owner) {
            wanted.push(owner.to_owned());
        }
    });
}

/// Saves the open city in place if a mod asked. Call outside any mod call.
pub(super) fn drain() {
    drain_with(Instant::now, save_open_city, refuse);
}

/// Saves the open city: `Ok` once a save was attempted (written or failed), else why none was.
fn save_open_city() -> Result<(), ReceiptReason> {
    let (Some(city), Some(app)) = (ctx().try_city(), ctx().try_sc4()) else {
        return Err(ReceiptReason::NoCity);
    };
    if city.is_save_disabled() {
        crate::log_line!("[mods] autosave skipped: saving is disabled for this city");
        return Err(ReceiptReason::SaveDisabled);
    }
    if !app.save_city(false) {
        crate::log_line!("[mods] autosave failed");
    }
    Ok(())
}

/// Tells `owner` its save request was refused for `reason` (a receipt after the next step, if it listens).
fn refuse(owner: &str, reason: ReceiptReason) {
    av_mods::site::command_refused(owner, &Command::Storage(StorageCommand::RequestAutoSave), reason);
}

/// [`drain`] with the clock, the save and the refusal given.
fn drain_with(
    clock: impl Fn() -> Instant,
    save: impl FnOnce() -> Result<(), ReceiptReason>,
    mut refuse: impl FnMut(&str, ReceiptReason),
) {
    let owners = WANTED.take();
    if owners.is_empty() {
        return;
    }
    let cooling = LAST_SAVE.get().is_some_and(|last| clock().saturating_duration_since(last) < COOLDOWN);
    let outcome = if cooling { Err(ReceiptReason::Cooldown) } else { save() };
    match outcome {
        Ok(()) => LAST_SAVE.set(Some(clock())),
        Err(reason) => owners.iter().for_each(|owner| refuse(owner, reason)),
    }
    // A request a mod made from the save's own hooks would otherwise save every frame: it is refused as too soon.
    WANTED.take().iter().for_each(|owner| refuse(owner, ReceiptReason::Cooldown));
}

/// Forgets the noted requests: no city is open, so each comes back to its mod refused.
pub(super) fn discard() {
    WANTED.take().iter().for_each(|owner| refuse(owner, ReceiptReason::NoCity));
}

#[cfg(test)]
pub(super) mod tests {
    use std::path::Path;

    use av_mods::site::{self, Session};
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
    use avenue_mod_api::{
        API, CommandReceiptEvent, Date, Hook, Hooks, NativeMod, Registrar, SimHost, TickEvent, command_op,
    };

    use super::*;

    /// The noted requests.
    fn wanted() -> Vec<String> {
        WANTED.with_borrow(Clone::clone)
    }

    /// A save that is always attempted, counted in `saves`.
    fn counted(saves: &Cell<u32>) -> impl FnOnce() -> Result<(), ReceiptReason> + '_ {
        || {
            saves.set(saves.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn a_deterministic_run_notes_no_request() {
        request("m", true);
        assert!(wanted().is_empty());
        request("m", false);
        request("m", false);
        assert_eq!(wanted(), ["m"], "one request per mod");
        // With no city open the request is dropped.
        drain();
        assert!(wanted().is_empty());
    }

    #[test]
    fn a_second_request_within_ten_seconds_is_not_saved() {
        let start = Instant::now();
        let saves = Cell::new(0);
        let refused = RefCell::new(Vec::new());
        let ask_at = |millis: u64| {
            request("m", false);
            drain_with(
                || start + Duration::from_millis(millis),
                counted(&saves),
                |owner, reason| {
                    refused.borrow_mut().push((owner.to_owned(), reason));
                },
            );
            assert!(wanted().is_empty(), "a skipped request does not wait");
        };
        ask_at(0);
        ask_at(0);
        ask_at(9_999);
        assert_eq!(saves.get(), 1);
        ask_at(10_000);
        assert_eq!(saves.get(), 2);
        ask_at(10_001);
        assert_eq!(saves.get(), 2);
        let cooled = ("m".to_owned(), ReceiptReason::Cooldown);
        assert_eq!(*refused.borrow(), [cooled.clone(), cooled.clone(), cooled]);
    }

    #[test]
    fn a_request_that_attempts_no_save_starts_no_cooldown() {
        let tried = Cell::new(0);
        for _ in 0..2 {
            request("m", false);
            drain_with(
                Instant::now,
                || {
                    tried.set(tried.get() + 1);
                    Err(ReceiptReason::SaveDisabled)
                },
                |_, _| {},
            );
        }
        assert_eq!(tried.get(), 2);
    }

    /// Logs each receipt it gets.
    #[derive(Default)]
    struct Hears;

    impl Hooks for Hears {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::CommandReceipt);
        }
        fn command_receipt(&self, host: &mut dyn SimHost, e: &mut CommandReceiptEvent) {
            host.log(&format!("receipt {} {:#06x} {} {}", e.system.0, e.command, e.status, e.reason));
        }
    }

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Hears) } }
    }

    /// Installs the mods `ids`, each a [`Hears`], on and trusted, on this thread's site.
    pub(in crate::mod_world) fn install(dir: &Path, ids: &[&'static str]) {
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        let mut linked = Vec::new();
        for &id in ids {
            choices.set_enabled(ModId::new(id).unwrap(), true);
            choices.set_trusted(format!("{id}@1.0.0"), true);
            let text = format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n[native]\n\
                 build = \"test\"\n"
            );
            linked.push(Linked { locales: &[], manifest: Box::leak(text.into_boxed_str()), entry });
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked,
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        site::install(Session { mods, world: Box::new(crate::mod_world::CityWorld) });
    }

    /// One simulator step (receipts are delivered at its end), then each mod's log.
    pub(in crate::mod_world) fn step_and_logs(ids: &[&str]) -> Vec<Vec<String>> {
        site::tick(|| TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY);
        site::with_mods(|m| ids.iter().map(|id| m.log_lines(id).iter().map(|l| (*l).to_owned()).collect()).collect())
            .unwrap()
    }

    /// Behaviour: when the save a mod asked for is refused (saving disabled), each mod that asked hears it once, as a
    /// refused `RequestAutoSave` receipt with the reason; a request made while the save runs is refused as too soon,
    /// and a request that saved gets no receipt. Why: an autosave mod must learn that its save did not happen.
    #[test]
    fn a_refused_autosave_tells_its_requester() {
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), &["asker", "other"]);
        let op = command_op(&Command::Storage(StorageCommand::RequestAutoSave));
        let line = |reason: ReceiptReason| format!("receipt 0 {op:#06x} 1 {}", reason as u8);
        request("asker", false);
        request("other", false);
        request("asker", false);
        drain_with(Instant::now, || Err(ReceiptReason::SaveDisabled), refuse);
        let disabled = step_and_logs(&["asker", "other"]);
        // A save that runs: the request made from its own hooks comes back as too soon.
        LAST_SAVE.set(None);
        request("asker", false);
        drain_with(
            Instant::now,
            || {
                request("other", false);
                Ok(())
            },
            refuse,
        );
        let saved = step_and_logs(&["asker", "other"]);
        LAST_SAVE.set(None);
        site::uninstall();
        assert_eq!(disabled, [vec![line(ReceiptReason::SaveDisabled)], vec![line(ReceiptReason::SaveDisabled)]]);
        assert_eq!(
            saved,
            [
                vec![line(ReceiptReason::SaveDisabled)],
                vec![line(ReceiptReason::SaveDisabled), line(ReceiptReason::Cooldown)]
            ]
        );
    }
}
