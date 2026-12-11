//! The HUD's side of region backups (`compat`, `compat.act` and the `regionBackup` option). Avenue-only; the rules
//! and the copy are [`crate::region_backup`]'s.
//!
//! While a mod that breaks original saves is loaded, opening a region over the HUD (or entering one of its cities)
//! follows the player's policy: ask, copy and say so, or only say so. A copy runs on its own thread, and no city is
//! entered, abandoned or region deleted while the open region is being copied.
//!
//! The policy is an engine UI setting, as the HUD's layout is: the options window's pick lasts for the session.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use av_iface::prelude::ctx;
use avenue_ui::state::{CompatNotice, CompatPrompt, CompatState, SettingChoice, SettingState, Value};
use avenue_ui::{CompatAction, UiStateSnapshot};

use super::Scene;
use crate::region_backup::{self, CompatBackupPolicy, CompatGate, RegionStep};

/// The option's name in the HUD's settings and calls.
pub(super) const SETTING_ID: &str = "regionBackup";
/// How long a notice stays unless the player closes it.
const NOTICE_FOR: Duration = Duration::from_secs(15);
/// Frames between two looks at the loaded mods while the region stays the same.
const SLOW_FRAMES: u32 = 30;

/// What the HUD must do after an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    Stay,
    /// Enter the city the player was on the way to.
    EnterCity,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Region {
    dir: PathBuf,
    name: String,
}

#[derive(Clone, Debug)]
enum Phase {
    Ask,
    Working,
    Done(PathBuf),
    Failed(String),
}

struct Prompt {
    phase: Phase,
    size: String,
    remember: bool,
    /// A city is waiting behind the dialog.
    entering: bool,
}

/// A copy under way.
struct Job {
    region: Region,
    mods: Vec<String>,
    done: Receiver<io::Result<PathBuf>>,
}

#[derive(Default)]
struct Compat {
    gate: CompatGate,
    /// The region on screen; none over a city.
    region: Option<Region>,
    /// The loaded mods that break original saves.
    mods: Vec<String>,
    prompt: Option<Prompt>,
    jobs: Vec<Job>,
    notice: Option<(CompatNotice, Instant)>,
    frames: u32,
}

thread_local! {
    static STATE: RefCell<Compat> = RefCell::default();
    /// The policy the engine's options window picked.
    static SESSION: Cell<Option<CompatBackupPolicy>> = const { Cell::new(None) };
}

// ---- The setting -----------------------------------------------------------------------------------------------------

/// The engine's pick; without one, ask.
fn pick(engine: Option<CompatBackupPolicy>) -> CompatBackupPolicy {
    engine.unwrap_or_default()
}

fn policy() -> CompatBackupPolicy {
    pick(SESSION.get())
}

fn set_policy(policy: CompatBackupPolicy) {
    SESSION.set(Some(policy));
}

/// Takes the policy picked in the options window; a value that names none changes nothing.
pub(super) fn set(value: &Value) -> bool {
    if let Some(policy) = value.as_str().and_then(CompatBackupPolicy::from_name) {
        set_policy(policy);
    }
    true
}

fn setting() -> SettingState {
    SettingState {
        id: SETTING_ID.to_owned(),
        tab: "game".to_owned(),
        label: "Region backup".to_owned(),
        kind: "choice".to_owned(),
        value: Value::String(policy().name().to_owned()),
        choices: CompatBackupPolicy::ALL
            .iter()
            .map(|p| SettingChoice { value: Value::String(p.name().to_owned()), label: p.label().to_owned() })
            .collect(),
    }
}

// ---- State -------------------------------------------------------------------------------------------------------------

/// The region the game has open.
fn active_region() -> Option<Region> {
    let nation = ctx().sc4().get_nation()?;
    let region = nation.get_active_region()?;
    let folder = region.get_directory_name().as_str().to_owned();
    if folder.is_empty() {
        return None;
    }
    let name = region.get_name().as_str().to_owned();
    Some(Region {
        dir: PathBuf::from(nation.get_region_directory().as_str()).join(&folder),
        name: if name.is_empty() { folder } else { name },
    })
}

/// Beside `Regions/` in the user's data folder, where the game never looks for regions.
pub(super) fn backups_root() -> io::Result<PathBuf> {
    let user = crate::sl::sc4().map(|app| app.get_user_data_directory()).unwrap_or_default();
    if user.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "the user data folder is unknown"));
    }
    Ok(PathBuf::from(user).join(region_backup::BACKUPS_FOLDER))
}

fn loaded_breaking_mods() -> Vec<String> {
    av_mods::site::with_mods(|mods| region_backup::active_save_breaking_mods(mods)).unwrap_or_default()
}

fn size_of(region: &Region) -> String {
    region_backup::dir_size_bytes(&region.dir)
        .map_or_else(|_| "unknown size".to_owned(), region_backup::format_byte_size)
}

/// Fills `compat` and adds the option to the options window's game tab. Over the region this is also where opening
/// one is noticed.
pub(super) fn read(scene: &Scene, snap: &mut UiStateSnapshot) {
    snap.settings.push(setting());
    let region = match scene {
        Scene::Region(_) => active_region(),
        Scene::City(_) => None,
    };
    STATE.with_borrow_mut(|state| {
        state.finish_jobs();
        state.look_at(region, policy);
        state.fill(&mut snap.compat);
    });
}

impl Compat {
    /// Notes the region on screen and does what its opening calls for.
    fn look_at(&mut self, region: Option<Region>, policy: impl Fn() -> CompatBackupPolicy) {
        self.frames = self.frames.wrapping_add(1);
        let changed = self.region != region;
        if changed {
            // The question was about the other region.
            self.prompt = None;
            self.region = region;
        }
        let Some(region) = self.region.clone() else { return };
        if self.prompt.is_some() || !(changed || self.frames % SLOW_FRAMES == 0) {
            return;
        }
        self.mods = loaded_breaking_mods();
        if self.mods.is_empty() || self.copying(&region) {
            return;
        }
        match self.gate.on_region(policy(), &region.dir, &self.mods) {
            RegionStep::Quiet => {}
            RegionStep::Prompt => self.ask(&region, false),
            RegionStep::Backup => {
                self.say("info", "Backing up the region", format!("{} ({})", region.name, size_of(&region)));
                self.start(region);
            }
            RegionStep::Notice => self.warn_incompatible(),
        }
    }

    fn ask(&mut self, region: &Region, entering: bool) {
        self.prompt = Some(Prompt { phase: Phase::Ask, size: size_of(region), remember: false, entering });
    }

    fn say(&mut self, kind: &str, title: &str, text: String) {
        let notice = CompatNotice { kind: kind.to_owned(), title: title.to_owned(), text };
        self.notice = Some((notice, Instant::now()));
    }

    fn warn_incompatible(&mut self) {
        let text = format!(
            "{}: cities saved now may not open in the original SimCity 4. No backup was made.",
            self.mods.join(", ")
        );
        self.say("warn", "Save compatibility", text);
    }

    fn copying(&self, region: &Region) -> bool {
        self.jobs.iter().any(|job| job.region == *region)
    }

    /// Copies the region on a thread of its own.
    fn start(&mut self, region: Region) {
        let (sender, done) = channel();
        let started = backups_root().and_then(|root| {
            let dir = region.dir.clone();
            let sender = sender.clone();
            std::thread::Builder::new().name("region-backup".to_owned()).spawn(move || {
                // A closed channel means the game is quitting; there is nobody to tell.
                let _ = sender.send(region_backup::backup_region_dir(&dir, &root, &region_backup::timestamp()));
            })
        });
        if let Err(error) = started {
            let _ = sender.send(Err(error));
        }
        self.jobs.push(Job { region, mods: self.mods.clone(), done });
    }

    /// Takes the results of the copies that ended.
    fn finish_jobs(&mut self) {
        let mut ended = Vec::new();
        self.jobs.retain(|job| {
            let result = match job.done.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Ok(result) => result,
                Err(TryRecvError::Disconnected) => Err(io::Error::other("the copy stopped unexpectedly")),
            };
            ended.push((job.region.clone(), job.mods.clone(), result));
            false
        });
        for (region, mods, result) in ended {
            let waiting = self.region.as_ref() == Some(&region);
            let prompt = self.prompt.as_mut().filter(|p| waiting && matches!(p.phase, Phase::Working));
            match result {
                Ok(folder) => {
                    self.gate.record_backup(&region.dir);
                    self.gate.acknowledge(&region.dir, &mods);
                    if let Some(prompt) = prompt {
                        prompt.phase = Phase::Done(folder);
                        self.notice = None;
                    } else {
                        let text = format!("Saved to {}", folder.display());
                        self.say("info", "Region backed up", text);
                    }
                }
                Err(error) => {
                    crate::log_line!("avenue: region backup of {}: {error}", region.dir.display());
                    // Not tried again until a city of the region is entered or the region is opened anew.
                    self.gate.decline(&region.dir);
                    match prompt {
                        Some(prompt) => prompt.phase = Phase::Failed(error.to_string()),
                        None => self.say("warn", "Region backup failed", error.to_string()),
                    }
                }
            }
        }
    }

    fn fill(&mut self, out: &mut CompatState) {
        if self.notice.as_ref().is_some_and(|(_, at)| at.elapsed() >= NOTICE_FOR) {
            self.notice = None;
        }
        out.notice = self.notice.as_ref().map(|(notice, _)| notice.clone());
        out.prompt = self.prompt.as_ref().zip(self.region.as_ref()).map(|(prompt, region)| {
            let mut shown = CompatPrompt {
                region: region.name.clone(),
                mods: self.mods.clone(),
                size: prompt.size.clone(),
                remember: prompt.remember,
                entering: prompt.entering,
                ..CompatPrompt::default()
            };
            let phase = match &prompt.phase {
                Phase::Ask => "ask",
                Phase::Working => "working",
                Phase::Done(folder) => {
                    shown.destination = folder.display().to_string();
                    "done"
                }
                Phase::Failed(error) => {
                    shown.error.clone_from(error);
                    "failed"
                }
            };
            phase.clone_into(&mut shown.phase);
            shown
        });
    }

    /// A city of the region on screen is about to be entered: true when it has to wait.
    fn hold_entry(&mut self, policy: CompatBackupPolicy) -> bool {
        let Some(region) = self.region.clone() else { return false };
        if let Some(prompt) = &mut self.prompt {
            prompt.entering = true;
            return true;
        }
        if self.copying(&region) {
            self.prompt =
                Some(Prompt { phase: Phase::Working, size: size_of(&region), remember: false, entering: true });
            return true;
        }
        if self.mods.is_empty() {
            return false;
        }
        match self.gate.on_entry(policy, &region.dir, &self.mods) {
            RegionStep::Quiet => false,
            RegionStep::Prompt => {
                self.ask(&region, true);
                true
            }
            RegionStep::Backup => {
                self.prompt =
                    Some(Prompt { phase: Phase::Working, size: size_of(&region), remember: false, entering: true });
                self.start(region);
                true
            }
            RegionStep::Notice => {
                self.warn_incompatible();
                false
            }
        }
    }

    /// The player's answer, and the policy to keep when they asked for it to be remembered.
    fn answer(&mut self, action: CompatAction) -> (Then, Option<CompatBackupPolicy>) {
        let stay = (Then::Stay, None);
        if action == CompatAction::Dismiss {
            self.notice = None;
            return stay;
        }
        let (Some(region), Some(prompt)) = (self.region.clone(), &mut self.prompt) else { return stay };
        let open = matches!(prompt.phase, Phase::Ask | Phase::Failed(_));
        let entering = if prompt.entering { Then::EnterCity } else { Then::Stay };
        let remember = prompt.remember;
        match action {
            CompatAction::Remember if open => {
                prompt.remember = !remember;
                stay
            }
            CompatAction::Backup if open => {
                prompt.phase = Phase::Working;
                self.start(region);
                (Then::Stay, remember.then_some(CompatBackupPolicy::Always))
            }
            CompatAction::Skip if open => {
                self.prompt = None;
                self.gate.acknowledge(&region.dir, &self.mods);
                (entering, remember.then_some(CompatBackupPolicy::Never))
            }
            CompatAction::Cancel if open => {
                self.prompt = None;
                self.gate.decline(&region.dir);
                stay
            }
            CompatAction::Proceed if matches!(prompt.phase, Phase::Done(_)) => {
                self.prompt = None;
                (entering, None)
            }
            _ => stay,
        }
    }
}

// ---- Calls -------------------------------------------------------------------------------------------------------------

/// Runs `compat.act`.
pub(super) fn act(action: CompatAction) -> Then {
    let (then, remembered) = STATE.with_borrow_mut(|state| state.answer(action));
    if let Some(policy) = remembered {
        set_policy(policy);
    }
    then
}

/// A city of the open region is about to be entered: true when the dialog now stands in the way.
pub(super) fn hold_entry() -> bool {
    let policy = policy();
    STATE.with_borrow_mut(|state| state.hold_entry(policy))
}

/// Whether the open region still has something to settle before a city of it is entered.
pub(super) fn unsettled() -> bool {
    STATE.with(|state| {
        state.try_borrow().is_ok_and(|state| {
            state
                .region
                .as_ref()
                .is_some_and(|region| state.copying(region) || !state.gate.settled(&region.dir, &state.mods))
        })
    })
}

/// Whether deleting or abandoning must wait because the open region is being copied; says so when it must.
pub(super) fn refuse_while_copying() -> bool {
    STATE.with_borrow_mut(|state| {
        let copying = state.region.as_ref().is_some_and(|region| state.copying(region));
        if copying {
            state.say("warn", "Backup in progress", "Wait for the region's backup to finish.".to_owned());
        }
        copying
    })
}

// ---- Going back to a backup ---------------------------------------------------------------------------------------

/// One backup of a region, as the restore dialogs list it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RegionBackup {
    /// The backup's folder name in the backups folder: what a restore names.
    pub id: String,
    /// When it was made, `YYYY-MM-DD HH:MM:SS` in local time (from its name).
    pub made: String,
    /// Its city tiles: the `.sc4` files it holds.
    pub tiles: usize,
}

impl RegionBackup {
    /// One line for a list: `2026-12-05 08:00:00 - 16 tiles`.
    pub(crate) fn line(&self) -> String {
        let s = if self.tiles == 1 { "" } else { "s" };
        format!("{} - {} tile{s}", self.made, self.tiles)
    }
}

/// The open region's backups, newest first (see [`list_region_backups_in`]).
///
/// # Errors
/// When the user data folder is unknown or the backups folder cannot be read.
pub(crate) fn list_region_backups(region_dir: &Path) -> io::Result<Vec<RegionBackup>> {
    list_region_backups_in(&backups_root()?, region_dir)
}

/// The slow half of restoring the region at `region_dir` from its backup `backup_id` (see [`stage_restore_in`]);
/// [`finish_restore`] puts the copy in place.
///
/// # Errors
/// As [`stage_restore_in`], or when the user data folder is unknown.
pub(crate) fn stage_restore(region_dir: &Path, backup_id: &str) -> io::Result<StagedRestore> {
    stage_restore_in(&backups_root()?, region_dir, backup_id, &region_backup::timestamp())
}

/// The backups of the region at `region_dir` in `root`, newest first: the folders named `<region>-YYYYMMDD-HHMMSS`
/// or `<region>-YYYYMMDD-HHMMSS-<n>` (as [`region_backup::backup_region_dir`] names them). A copy still being
/// written, a file or a link are not backups. No backups folder means no backups.
///
/// # Errors
/// When `region_dir` has no name or `root` cannot be read.
pub(crate) fn list_region_backups_in(root: &Path, region_dir: &Path) -> io::Result<Vec<RegionBackup>> {
    let folder = folder_name(region_dir)?;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        let Some((stamp, number)) = backup_stamp(&folder, &name) else { continue };
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let made = format!(
            "{}-{}-{} {}:{}:{}",
            &stamp[0..4],
            &stamp[4..6],
            &stamp[6..8],
            &stamp[9..11],
            &stamp[11..13],
            &stamp[13..15]
        );
        let key = (stamp.to_owned(), number);
        found.push((key, RegionBackup { id: name, made, tiles: city_files(&entry.path()) }));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(found.into_iter().map(|(_, backup)| backup).collect())
}

/// The stamp and the number (1 for none) of the backup folder `name` of the region folder `folder`, or `None` when
/// `name` is not one.
fn backup_stamp<'a>(folder: &str, name: &'a str) -> Option<(&'a str, u32)> {
    let rest = name.strip_prefix(folder)?.strip_prefix('-')?;
    let (stamp, number) = match rest.split_at_checked(15)? {
        (stamp, "") => (stamp, 1),
        (stamp, tail) => (stamp, tail.strip_prefix('-')?.parse::<u32>().ok().filter(|n| *n >= 2)?),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    (stamp.as_bytes()[8] == b'-' && digits(&stamp[..8]) && digits(&stamp[9..])).then_some((stamp, number))
}

/// The city files (`.sc4`) in the folder `dir`.
fn city_files(dir: &Path) -> usize {
    fs::read_dir(dir).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter(|e| Path::new(&e.file_name()).extension().is_some_and(|x| x.eq_ignore_ascii_case("sc4")))
            .count()
    })
}

fn folder_name(region_dir: &Path) -> io::Result<String> {
    region_dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the region folder has no name"))
}

fn refused(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.to_owned())
}

/// A backup copied beside the region, ready to take its place ([`finish_restore`]).
#[derive(Debug)]
pub(crate) struct StagedRestore {
    /// The folder beside the region that holds the copy, and the replaced region for a moment.
    staging: PathBuf,
    /// The copy of the backup.
    copy: PathBuf,
    /// The backup made of the region as it was.
    pub kept: PathBuf,
}

impl StagedRestore {
    /// Drops the copy waiting beside the region, for a restore that will not finish; the region and the backup kept
    /// of it stay as they are.
    pub(crate) fn discard(&self) {
        let _ = fs::remove_dir_all(&self.staging);
    }
}

/// The slow half of a restore, which may run on a thread of its own: checks that `backup_id` names one of the
/// region's own backups in `root` (by its folder name only), copies it beside the region (on the same disk, so it
/// can take the region's place in one rename) and checks the copy, then backs the region up as it is now (stamped
/// `stamp`), so a restore never loses anything. The region itself is not touched.
///
/// # Errors
/// `InvalidInput` when `backup_id` is not one of the region's backups; otherwise when a copy fails. Nothing is left
/// beside the region then.
pub(crate) fn stage_restore_in(
    root: &Path,
    region_dir: &Path,
    backup_id: &str,
    stamp: &str,
) -> io::Result<StagedRestore> {
    let mut parts = Path::new(backup_id).components();
    let plain =
        matches!((parts.next(), parts.next()), (Some(Component::Normal(_)), None)) && !backup_id.contains(['/', '\\']);
    if !plain || !list_region_backups_in(root, region_dir)?.iter().any(|b| b.id == backup_id) {
        return Err(refused("not a backup of this region"));
    }
    let backup = root.join(backup_id);
    if fs::canonicalize(&backup)?.parent() != Some(fs::canonicalize(root)?.as_path()) {
        return Err(refused("the backup is not in the backups folder"));
    }
    let folder = folder_name(region_dir)?;
    let parent = region_dir.parent().ok_or_else(|| refused("the region folder has no parent"))?;
    let staging = parent.join(format!(".{folder}.restore"));
    if staging.exists() {
        // Left by a restore that stopped half-way: it is ours.
        fs::remove_dir_all(&staging)?;
    }
    let staged = (|| {
        let copy = region_backup::backup_region_dir(&backup, &staging, "restore")?;
        if !region_backup::holds_the_same_files(&copy, &backup, "") {
            return Err(io::Error::other("the copy of the backup does not match it"));
        }
        let kept = region_backup::backup_region_dir(region_dir, root, stamp)?;
        Ok(StagedRestore { staging: staging.clone(), copy, kept })
    })();
    if staged.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    staged
}

/// The quick half of a restore: the copy takes the region's place (two renames on the same disk) and the replaced
/// region, already kept as a backup, is removed. When the copy cannot take its place the region is put back.
///
/// # Errors
/// When a rename fails. The region is then as it was, unless it could not even be put back: it stays in the
/// staging folder beside the region and in the backup [`StagedRestore::kept`].
pub(crate) fn finish_restore(region_dir: &Path, staged: &StagedRestore) -> io::Result<()> {
    let replaced = staged.staging.join("replaced");
    if let Err(error) = fs::rename(region_dir, &replaced) {
        let _ = fs::remove_dir_all(&staged.staging);
        return Err(error);
    }
    if let Err(error) = fs::rename(&staged.copy, region_dir) {
        if fs::rename(&replaced, region_dir).is_ok() {
            let _ = fs::remove_dir_all(&staged.staging);
        }
        return Err(error);
    }
    let _ = fs::remove_dir_all(&staged.staging);
    Ok(())
}

/// Puts the region at `region_dir` back as its backup `backup_id` in `root` holds it, byte for byte and with the
/// backup's file times ([`stage_restore_in`], then [`finish_restore`]). Returns the backup made of the region as it
/// was. Other backups, and the one restored, are never changed. The game runs the two halves apart, the copy on a
/// thread and the swap while it has let go of the region.
///
/// # Errors
/// As [`stage_restore_in`] and [`finish_restore`].
#[cfg(test)]
pub(crate) fn restore_region_backup_in(
    root: &Path,
    region_dir: &Path,
    backup_id: &str,
    stamp: &str,
) -> io::Result<PathBuf> {
    let staged = stage_restore_in(root, region_dir, backup_id, stamp)?;
    finish_restore(region_dir, &staged)?;
    Ok(staged.kept)
}

#[cfg(test)]
mod tests {

    use super::*;

    /// A state looking at a region with one save-breaking mod loaded.
    fn state() -> Compat {
        Compat {
            region: Some(Region { dir: PathBuf::from("/nowhere/Regions/Timbuktu"), name: "Timbuktu".to_owned() }),
            mods: vec!["Save Stamp Demo".to_owned()],
            ..Compat::default()
        }
    }

    fn shown(state: &mut Compat) -> Option<CompatPrompt> {
        let mut out = CompatState::default();
        state.fill(&mut out);
        out.prompt
    }

    /// Avenue-only. Without a pick from the options window the policy asks.
    #[test]
    fn the_backup_policy_asks_by_default() {
        assert_eq!(pick(None), CompatBackupPolicy::Ask);
        assert_eq!(pick(Some(CompatBackupPolicy::Never)), CompatBackupPolicy::Never);
    }

    /// Avenue-only. Cancel enters nothing and the next entry asks again; going on without a backup enters and stays
    /// settled.
    #[test]
    fn cancel_stays_and_skip_goes_on() {
        let mut state = state();
        assert!(state.hold_entry(CompatBackupPolicy::Ask));
        let prompt = shown(&mut state).expect("the dialog");
        assert_eq!((prompt.phase.as_str(), prompt.entering), ("ask", true));
        assert_eq!(prompt.mods, ["Save Stamp Demo"]);
        assert_eq!(state.answer(CompatAction::Cancel), (Then::Stay, None));
        assert!(shown(&mut state).is_none());
        assert!(state.hold_entry(CompatBackupPolicy::Ask), "asked again");
        assert_eq!(state.answer(CompatAction::Skip), (Then::EnterCity, None));
        assert!(!state.hold_entry(CompatBackupPolicy::Ask));
        assert!(state.jobs.is_empty(), "nothing was copied");
    }

    /// Avenue-only. "Remember my choice" turns the answer into the policy; cancelling never does.
    #[test]
    fn a_remembered_answer_becomes_the_policy() {
        let mut first = state();
        assert!(first.hold_entry(CompatBackupPolicy::Ask));
        first.answer(CompatAction::Remember);
        assert!(shown(&mut first).is_some_and(|p| p.remember));
        assert_eq!(first.answer(CompatAction::Skip), (Then::EnterCity, Some(CompatBackupPolicy::Never)));
        let mut second = state();
        assert!(second.hold_entry(CompatBackupPolicy::Ask));
        second.answer(CompatAction::Remember);
        assert_eq!(second.answer(CompatAction::Cancel), (Then::Stay, None));
    }

    /// Avenue-only. A failed copy is reported in the dialog, enters nothing by itself and offers the other answers.
    #[test]
    fn a_failed_copy_is_shown_and_does_not_go_on() {
        let mut state = state();
        assert!(state.hold_entry(CompatBackupPolicy::Always));
        assert_eq!(shown(&mut state).expect("the dialog").phase, "working");
        assert_eq!(state.answer(CompatAction::Cancel), (Then::Stay, None));
        assert!(shown(&mut state).is_some(), "a copy under way is not dismissed");
        // There is no game here to name the user folder, so the copy fails.
        let (sender, done) = channel();
        sender.send(Err(io::Error::other("disk full"))).unwrap();
        state.jobs[0].done = done;
        state.finish_jobs();
        let prompt = shown(&mut state).expect("the dialog");
        assert_eq!((prompt.phase.as_str(), prompt.error.as_str()), ("failed", "disk full"));
        assert_eq!(state.answer(CompatAction::Skip), (Then::EnterCity, None));
    }
}

#[cfg(test)]
mod restore_tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;

    use super::*;

    /// Every file under `root` with its bytes, by path under `root`; folders as empty entries.
    fn tree(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
        let mut out = BTreeMap::new();
        let mut folders = vec![root.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                let key = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    out.insert(key, None);
                    folders.push(path);
                } else {
                    out.insert(key, Some(fs::read(&path).unwrap()));
                }
            }
        }
        out
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// `Regions/Timbuktu` with a region.ini, three city files and a picture folder, and an empty backups folder.
    fn region(base: &Path) -> (PathBuf, PathBuf) {
        let dir = base.join("Regions").join("Timbuktu");
        write(&dir.join("region.ini"), b"[Regional Settings]\nName=Timbuktu\n");
        write(&dir.join("config.bmp"), &[1, 2, 3, 4]);
        for (i, name) in ["City - North.sc4", "City - South.sc4", "City - East.SC4"].iter().enumerate() {
            write(&dir.join(name), &vec![u8::try_from(i).unwrap(); 1000 + i]);
        }
        write(&dir.join("Pictures").join("shot.png"), b"png");
        let root = base.join(region_backup::BACKUPS_FOLDER);
        fs::create_dir_all(&root).unwrap();
        (dir, root)
    }

    /// Avenue-only. A region's backups are the folders named after the region and a `YYYYMMDD-HHMMSS` stamp (with a
    /// number when two share a stamp), newest first, each with when it was made and its city tiles (its `.sc4`
    /// files). Another region's backups, a copy still being written (`.tmp`), a file and a folder whose name only
    /// starts like a backup's are not listed; a missing backups folder lists nothing.
    #[test]
    fn a_regions_backups_are_listed_newest_first() {
        let base = tempfile::tempdir().unwrap();
        let (dir, root) = region(base.path());
        assert_eq!(list_region_backups_in(&base.path().join("none"), &dir).unwrap(), []);
        region_backup::backup_region_dir(&dir, &root, "20261201-101500").unwrap();
        region_backup::backup_region_dir(&dir, &root, "20261205-080000").unwrap();
        fs::remove_file(dir.join("City - East.SC4")).unwrap();
        region_backup::backup_region_dir(&dir, &root, "20261205-080000").unwrap();
        for stray in ["Timbuktu-20261206-000000.tmp", "Other-20261207-000000", "Timbuktu Extra-20261208-000000"] {
            fs::create_dir_all(root.join(stray)).unwrap();
        }
        fs::create_dir_all(root.join("Timbuktu-20261209-000000-x")).unwrap();
        fs::write(root.join("Timbuktu-20261210-000000"), b"a file").unwrap();

        let listed = list_region_backups_in(&root, &dir).unwrap();
        let summary: Vec<(&str, &str, usize)> =
            listed.iter().map(|b| (b.id.as_str(), b.made.as_str(), b.tiles)).collect();
        assert_eq!(
            summary,
            [
                ("Timbuktu-20261205-080000-2", "2026-12-05 08:00:00", 2),
                ("Timbuktu-20261205-080000", "2026-12-05 08:00:00", 3),
                ("Timbuktu-20261201-101500", "2026-12-01 10:15:00", 3),
            ]
        );
    }

    /// Avenue-only. A restore only names one of the region's own backups by its folder name: a path that leaves the
    /// backups folder, an absolute path, another region's backup, an empty or unknown name are all refused, and
    /// nothing on disk changes.
    #[test]
    fn a_restore_names_only_one_of_the_regions_own_backups() {
        let base = tempfile::tempdir().unwrap();
        let (dir, root) = region(base.path());
        region_backup::backup_region_dir(&dir, &root, "20261201-101500").unwrap();
        let other = base.path().join("Regions").join("Other");
        write(&other.join("region.ini"), b"other");
        region_backup::backup_region_dir(&other, &root, "20261202-000000").unwrap();
        let outside = base.path().join("Timbuktu-20261203-000000");
        write(&outside.join("region.ini"), b"outside");
        let before = (tree(&dir), tree(&root));

        let absolute = outside.to_string_lossy().into_owned();
        let refused = [
            "",
            ".",
            "..",
            "../Timbuktu-20261203-000000",
            "Timbuktu-20261201-101500/../../Timbuktu-20261203-000000",
            "Timbuktu-20261201-101500/Pictures",
            "Timbuktu-20261201-101500\\..\\..",
            absolute.as_str(),
            "Other-20261202-000000",
            "Timbuktu-20261231-235959",
        ];
        for id in refused {
            let error = restore_region_backup_in(&root, &dir, id, "20261210-120000").expect_err(id);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{id}: {error}");
        }
        assert_eq!((tree(&dir), tree(&root)), before, "nothing changed");
    }

    /// Avenue-only. Restoring puts the region back exactly as the backup holds it, byte for byte (a file changed
    /// since comes back, one added goes, one removed returns), and every file keeps the backup's time. The backup
    /// itself and every other backup stay as they were; the region as it was before the restore is kept as a new
    /// backup, and nothing is left beside the region.
    #[test]
    fn a_restore_puts_the_backup_back_byte_for_byte() {
        let base = tempfile::tempdir().unwrap();
        let (dir, root) = region(base.path());
        let older = region_backup::backup_region_dir(&dir, &root, "20261130-090000").unwrap();
        write(&dir.join("City - North.sc4"), b"changed after the old backup");
        let chosen = region_backup::backup_region_dir(&dir, &root, "20261201-101500").unwrap();
        let (older_before, chosen_before) = (tree(&older), tree(&chosen));

        write(&dir.join("City - North.sc4"), b"played after the backup");
        write(&dir.join("City - New.sc4"), b"a city founded later");
        fs::remove_file(dir.join("City - South.sc4")).unwrap();
        let replaced = tree(&dir);

        let kept = restore_region_backup_in(&root, &dir, "Timbuktu-20261201-101500", "20261210-120000").unwrap();

        assert_eq!(tree(&dir), chosen_before, "the region is the backup, byte for byte");
        assert!(region_backup::holds_the_same_files(&chosen, &dir, ""), "with the backup's file times");
        assert_eq!(tree(&chosen), chosen_before, "the backup is untouched");
        assert_eq!(tree(&older), older_before, "other backups are untouched");
        assert_eq!(kept, root.join("Timbuktu-20261210-120000"));
        assert_eq!(tree(&kept), replaced, "the region as it was is kept");
        let regions: Vec<String> = fs::read_dir(dir.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(regions, ["Timbuktu"], "nothing left beside the region");
        let ids: Vec<String> = list_region_backups_in(&root, &dir).unwrap().into_iter().map(|b| b.id).collect();
        assert_eq!(ids, ["Timbuktu-20261210-120000", "Timbuktu-20261201-101500", "Timbuktu-20261130-090000"]);
    }
}
