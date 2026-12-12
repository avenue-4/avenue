//! The region's calls and the replicas of its long jobs: the mega city conversion, the backup restore and the
//! save-compatibility backup. The game runs each job on a thread of its own; the preview counts it down in
//! [`PreviewCityState::advance`].

use avenue_ui::UiStateSnapshot;
use avenue_ui::call::{CompatAction, RegionAction};
use avenue_ui::state::{CompatPrompt, ModalState, RegionBackupEntry, RegionCity, RegionEntry, RegionPick, RegionState};

use super::{Applied, COMPAT_SECONDS, JOB_SECONDS, PendingModal, PreviewCityState, SAVED_SECONDS, city, sim, strings};
use crate::mods::ModCatalog;

/// A click this close to a city's spot, in logical pixels, picks the city.
pub const PICK_RADIUS: f32 = 60.0;

/// The calls that change the region: they wait while a conversion or a restore runs. Game ref: `region.rs`
/// `changes_the_region`.
fn changes_the_region(action: RegionAction) -> bool {
    matches!(
        action,
        RegionAction::Delete
            | RegionAction::Abandon
            | RegionAction::Open
            | RegionAction::New
            | RegionAction::Play
            | RegionAction::Found
            | RegionAction::Save
            | RegionAction::MegaCityConfirm
            | RegionAction::RestoreBackupConfirm
    )
}

/// The calls that destroy what the player has: refused while the compatibility backup is being copied. Game ref:
/// `region.rs` `is_destructive`.
fn is_destructive(action: RegionAction) -> bool {
    matches!(
        action,
        RegionAction::Delete
            | RegionAction::Abandon
            | RegionAction::MegaCityConfirm
            | RegionAction::RestoreBackupConfirm
    )
}

/// `region.act(action, id)`. Game ref: `region.rs` `act`: calls that change the region wait while a conversion or
/// a restore runs; renaming is not something the game's region view can do.
pub(super) fn act(state: &mut PreviewCityState, action: RegionAction, id: &str) -> Applied {
    if is_destructive(action) && state.world.compat.running() {
        return Applied::done(format!("region.act({action:?}) refused while the region is being backed up"));
    }
    if changes_the_region(action) && (state.world.mega.running() || state.world.restore.running()) {
        return Applied::done(format!("region.act({action:?}) waits: the region is being converted or restored"));
    }
    let applied = match action {
        RegionAction::Pick => pick(state, id),
        RegionAction::Unpick => {
            state.snapshot.region.picked = None;
            Applied::done("card closed")
        }
        RegionAction::Play => play(state, if id.is_empty() { picked_city(state) } else { id.to_owned() }.as_str()),
        RegionAction::Found => found(state),
        RegionAction::Abandon => ask_abandon(state, if id.is_empty() { picked_city(state) } else { id.to_owned() }),
        RegionAction::ToggleNames => {
            let region = &mut state.snapshot.region;
            region.show_names = !region.show_names;
            Applied::done(if region.show_names { "names shown" } else { "names hidden" })
        }
        RegionAction::ToggleBorders => {
            let region = &mut state.snapshot.region;
            region.show_borders = !region.show_borders;
            Applied::done(if region.show_borders { "borders shown" } else { "borders hidden" })
        }
        RegionAction::Options => Applied::done("the options window is the HUD's own: nothing to run"),
        RegionAction::Save => {
            state.snapshot.region.saved = true;
            state.world.saved_left = SAVED_SECONDS;
            Applied::done("region saved")
        }
        RegionAction::Open => open(state, id),
        RegionAction::New => new_region(state),
        RegionAction::Delete => delete_region(state),
        RegionAction::Rename | RegionAction::RenameCity => {
            Applied::unwired("the game's region view cannot rename: not run")
        }
        RegionAction::MegaCity => mega_ask(state),
        RegionAction::MegaCityCancel => {
            let mega = &mut state.world.mega;
            if mega.running() {
                Applied::done("a conversion under way is not cancelled")
            } else {
                mega.open = false;
                mega.error.clear();
                Applied::done("conversion dialog closed")
            }
        }
        RegionAction::MegaCityConfirm => mega_confirm(state),
        RegionAction::RestoreBackup => {
            let restore = &mut state.world.restore;
            if !restore.running() {
                restore.open = true;
                restore.error.clear();
            }
            Applied::done("restore dialog")
        }
        RegionAction::RestoreBackupCancel => {
            let restore = &mut state.world.restore;
            if restore.running() {
                Applied::done("a restore under way is not cancelled")
            } else {
                restore.open = false;
                restore.error.clear();
                Applied::done("restore dialog closed")
            }
        }
        RegionAction::RestoreBackupConfirm => restore_confirm(state, id),
        RegionAction::ModButton => Applied::done(format!("handed to the mod: button {id}")),
        RegionAction::ModConfirmYes | RegionAction::ModConfirmNo => answer_mod_question(state, action, id),
    };
    fill(state);
    applied
}

/// The picked city's id (empty for unclaimed land or nothing picked).
fn picked_city(state: &PreviewCityState) -> String {
    state.snapshot.region.picked.as_ref().map(|p| p.city.clone()).unwrap_or_default()
}

/// A number from an id, the same every run: the card's made-up figures.
fn id_hash(id: &str) -> u32 {
    id.bytes().fold(2_166_136_261_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(16_777_619))
}

/// The card of the region's city `id`: the city as left when it is the one kept, made-up figures otherwise.
fn pick(state: &mut PreviewCityState, id: &str) -> Applied {
    let Some(city) = state.snapshot.region.cities.iter().find(|c| c.id == id).cloned() else {
        return Applied::done(format!("no city {id}: nothing changed"));
    };
    let hash = id_hash(id);
    let kept = state.world.city_kept.as_deref().filter(|_| state.world.playing == id);
    let residential = 45 + (hash % 25) as i32;
    let commercial = 15 + (hash / 25 % 20) as i32;
    let size = match city.population {
        0 => "New town",
        1..20_000 => "Small town",
        20_000..100_000 => "Medium city",
        _ => "Large city",
    };
    state.snapshot.region.picked = Some(RegionPick {
        city: city.id.clone(),
        name: city.name.clone(),
        sub: size.to_owned(),
        population: kept.map_or(city.population, |k| k.city.population),
        mix: vec![residential, commercial, 100 - residential - commercial],
        rating: kept.map_or(40 + (hash / 500 % 50) as i32, |k| k.city.rating),
        funds: kept.map_or(i64::from(hash % 900) * 1_000 + 20_000, |k| k.funds.balance),
        played: state.snapshot.date.label.clone(),
        text: String::new(),
        x: city.x,
        y: city.y,
    });
    Applied::done(format!("{} picked", city.name))
}

/// A click on the region's land: a city's tile picks the city, any other tile picks unclaimed land to found one on.
pub(super) fn world_click(state: &mut PreviewCityState, x: f32, y: f32) -> bool {
    let near = state
        .snapshot
        .region
        .cities
        .iter()
        .map(|c| (c.id.clone(), (c.x - x).hypot(c.y - y)))
        .filter(|(_, distance)| *distance <= PICK_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = near {
        pick(state, &id);
        return true;
    }
    let table = strings(state.world.locale);
    state.snapshot.region.picked = Some(RegionPick {
        name: table.text("unclaimed"),
        sub: table.text("unclaimed_sub"),
        text: table.text("unclaimed_text"),
        x,
        y,
        ..RegionPick::default()
    });
    true
}

/// Copies what belongs to one city (its figures, menus, budget, advisors, views) from `from` into `into`, leaving
/// what belongs to the game (the region, the options, the mods, the radio) as it is.
fn take_city(from: &UiStateSnapshot, into: &mut UiStateSnapshot) {
    into.city.clone_from(&from.city);
    into.funds.clone_from(&from.funds);
    into.date.clone_from(&from.date);
    into.rci.clone_from(&from.rci);
    into.camera.clone_from(&from.camera);
    into.active_tool.clone_from(&from.active_tool);
    into.query_target.clone_from(&from.query_target);
    into.minimap.clone_from(&from.minimap);
    into.polls.clone_from(&from.polls);
    into.news.clone_from(&from.news);
    into.build_menu.clone_from(&from.build_menu);
    into.budget.clone_from(&from.budget);
    into.advisors.clone_from(&from.advisors);
    into.notes.clone_from(&from.notes);
    into.demand.clone_from(&from.demand);
    into.graphs.clone_from(&from.graphs);
    into.data_views.clone_from(&from.data_views);
    into.neighbors.clone_from(&from.neighbors);
    into.mysims.clone_from(&from.mysims);
}

/// Enters a city: the one kept when it is the same, else a city made from the sample's.
fn enter(state: &mut PreviewCityState, id: &str, city: Option<&RegionCity>) {
    let kept = state.world.city_kept.take().filter(|_| state.world.playing == id && !id.is_empty());
    let from = match kept {
        Some(kept) => *kept,
        None => {
            let mut made = PreviewCityState::sample().snapshot;
            if let Some(city) = city {
                made.city.name.clone_from(&city.name);
                made.city.population = city.population;
                made.city.growth = city.population / 600;
                made.city.rating = 40 + (id_hash(id) / 500 % 50) as i32;
                made.funds.balance = i64::from(id_hash(id) % 900) * 1_000 + 20_000;
            }
            made
        }
    };
    take_city(&from, &mut state.snapshot);
    id.clone_into(&mut state.world.playing);
    state.world.budget_base.clear();
    state.snapshot.region.picked = None;
    "city".clone_into(&mut state.snapshot.scene);
    city::relabel(state);
    sim::relabel_date(state);
}

/// `region.act('play', id)`: enters the city (asking the compatibility question first when it stands in the way).
fn play(state: &mut PreviewCityState, id: &str) -> Applied {
    let Some(city) = state.snapshot.region.cities.iter().find(|c| c.id == id).cloned() else {
        return Applied::done(format!("no city {id}: nothing changed"));
    };
    enter(state, id, Some(&city));
    Applied::done(format!("playing {}", city.name))
}

/// `region.act('found')`: a new city on the unclaimed land picked, in God mode and not established.
fn found(state: &mut PreviewCityState) -> Applied {
    let Some(land) = state.snapshot.region.picked.clone().filter(|p| p.city.is_empty()) else {
        return Applied::done("no unclaimed land picked: nothing changed");
    };
    state.world.city_kept = None;
    enter(state, "", None);
    city::unfound(state);
    state.world.plot = Some((land.x, land.y));
    Applied::done("a new city founded: God mode")
}

/// Shows the region, the city kept for when it is played again. A city founded since it was left is put on the map
/// where its land was; the played city's population is the region's.
pub fn show_region(state: &mut PreviewCityState) {
    if state.snapshot.scene == "region" {
        return;
    }
    let (playing, plot) = (state.world.playing.clone(), state.world.plot.take());
    let snapshot = &mut state.snapshot;
    if playing.is_empty() {
        if let (Some((x, y)), true) = (plot, snapshot.city.established) {
            state.world.serial += 1;
            let id = format!("city-{}", state.world.serial);
            snapshot.region.cities.push(RegionCity {
                id: id.clone(),
                name: snapshot.city.name.clone(),
                population: snapshot.city.population,
                x,
                y,
            });
            snapshot.region.population += snapshot.city.population;
            state.world.playing = id;
        }
    } else if let Some(city) = snapshot.region.cities.iter_mut().find(|c| c.id == playing) {
        snapshot.region.population += snapshot.city.population - city.population;
        city.population = snapshot.city.population;
    }
    let established = state.snapshot.city.established;
    state.world.city_kept = established.then(|| Box::new(state.snapshot.clone()));
    let snapshot = &mut state.snapshot;
    "region".clone_into(&mut snapshot.scene);
    snapshot.region.picked = None;
    snapshot.active_tool = None;
    snapshot.query_target = None;
    snapshot.modal = None;
    state.world.pending = None;
    fill(state);
}

/// `region.act('abandon', id)`: the game asks first; see [`abandon`].
fn ask_abandon(state: &mut PreviewCityState, id: String) -> Applied {
    let Some(city) = state.snapshot.region.cities.iter().find(|c| c.id == id).cloned() else {
        return Applied::done(format!("no city {id}: nothing changed"));
    };
    if state.snapshot.region.picked.as_ref().is_none_or(|p| p.city != id) {
        pick(state, &id);
    }
    state.snapshot.modal = Some(ModalState {
        title: state.text("abandon_title").replace("{name}", &city.name),
        text: state.text("abandon_text"),
        buttons: vec![state.text("cancel"), state.text("abandon")],
        ..ModalState::default()
    });
    state.world.pending = Some(PendingModal::Abandon { city: id });
    Applied::done(format!("asks to abandon {}", city.name))
}

/// Takes the city `id` off the region's map: its land is unclaimed again.
pub(super) fn abandon(state: &mut PreviewCityState, id: &str) {
    let region = &mut state.snapshot.region;
    if let Some(at) = region.cities.iter().position(|c| c.id == id) {
        let city = region.cities.remove(at);
        region.population -= city.population;
    }
    region.picked = None;
    if state.world.playing == id {
        state.world.city_kept = None;
        state.world.playing.clear();
    }
}

/// `region.act('open', id)`: shows another region of the list, the one shown kept as it is.
fn open(state: &mut PreviewCityState, id: &str) -> Applied {
    let Some(entry) = state.snapshot.region.regions.iter().find(|r| r.id == id).cloned() else {
        return Applied::done(format!("no region {id}: nothing changed"));
    };
    if entry.current {
        return Applied::done(format!("{} is open already", entry.name));
    }
    switch_region(state, &entry);
    Applied::done(format!("region {} opened", entry.name))
}

/// Keeps the region shown and shows `entry`'s (an empty one the first time).
fn switch_region(state: &mut PreviewCityState, entry: &RegionEntry) {
    let region = &mut state.snapshot.region;
    if let Some(current) = region.regions.iter().find(|r| r.current) {
        state.world.regions.insert(current.id.clone(), region.clone());
    }
    let list = std::mem::take(&mut region.regions);
    let (names, borders) = (region.show_names, region.show_borders);
    *region = state.world.regions.remove(&entry.id).unwrap_or_else(|| RegionState {
        name: entry.name.clone(),
        tiles: "16 tiles".to_owned(),
        ..RegionState::default()
    });
    region.regions = list;
    for other in &mut region.regions {
        other.current = other.id == entry.id;
    }
    (region.show_names, region.show_borders) = (names, borders);
    region.picked = None;
    state.world.city_kept = None;
    state.world.playing.clear();
}

/// `region.act('new')`: a new empty region, shown at once.
fn new_region(state: &mut PreviewCityState) -> Applied {
    state.world.serial += 1;
    let table = strings(state.world.locale);
    let entry = RegionEntry {
        id: format!("region-{}", state.world.serial),
        name: format!("{} {}", table.text("new_region"), state.world.serial),
        detail: table.text("new_region_detail"),
        current: false,
    };
    state.snapshot.region.regions.push(entry.clone());
    switch_region(state, &entry);
    Applied::done(format!("region {} made", entry.name))
}

/// `region.act('delete')`: deletes the region shown and shows the first one left. The last region is kept.
fn delete_region(state: &mut PreviewCityState) -> Applied {
    let region = &mut state.snapshot.region;
    if region.regions.len() < 2 {
        return Applied::done("the last region is not deleted");
    }
    let Some(at) = region.regions.iter().position(|r| r.current) else { return Applied::done("no region shown") };
    let gone = region.regions.remove(at);
    state.world.regions.remove(&gone.id);
    let first = state.snapshot.region.regions[0].clone();
    // The deleted region is not kept: switch without stashing it.
    let region = &mut state.snapshot.region;
    let list = std::mem::take(&mut region.regions);
    let (names, borders) = (region.show_names, region.show_borders);
    *region = state.world.regions.remove(&first.id).unwrap_or_else(|| RegionState {
        name: first.name.clone(),
        tiles: "16 tiles".to_owned(),
        ..RegionState::default()
    });
    region.regions = list;
    for other in &mut region.regions {
        other.current = other.id == first.id;
    }
    (region.show_names, region.show_borders) = (names, borders);
    state.world.city_kept = None;
    state.world.playing.clear();
    Applied::done(format!("region {} deleted", gone.name))
}

/// Opens the conversion dialog, while the mod runs and the region is not one mega city already. Game ref:
/// `region.rs` `Mega::ask`.
fn mega_ask(state: &mut PreviewCityState) -> Applied {
    let mega = &mut state.world.mega;
    if !state.world.large_city_running {
        return Applied::done("the Giant City mod is not running: nothing changed");
    }
    if state.snapshot.region.is_large_city {
        return Applied::done("the region is one mega city already");
    }
    if !mega.running() {
        mega.open = true;
        mega.error.clear();
    }
    Applied::done("conversion dialog")
}

/// Starts the backup and the conversion; never while a restore runs. Game ref: `region.rs` `Mega::confirm`.
fn mega_confirm(state: &mut PreviewCityState) -> Applied {
    let mega = &mut state.world.mega;
    if !(mega.open && !mega.running() && state.world.large_city_running) || state.world.restore.running() {
        return Applied::done("no conversion to start: nothing changed");
    }
    mega.left = Some(JOB_SECONDS);
    mega.error.clear();
    Applied::done("converting")
}

/// Starts restoring the backup `id`; never while a conversion runs. Game ref: `region.rs` `Restore::confirm`.
fn restore_confirm(state: &mut PreviewCityState, id: &str) -> Applied {
    if state.world.restore.running() || state.world.mega.running() {
        return Applied::done("busy: nothing changed");
    }
    let restore = &mut state.world.restore;
    restore.open = true;
    restore.error.clear();
    restore.left = Some(JOB_SECONDS);
    id.clone_into(&mut restore.target);
    Applied::done(format!("restoring {id}"))
}

/// The player answers the question a mod asks (`<owner>/<id>`): it goes away and its answer goes to the mod, once.
/// Game ref: `region.rs` `act_for_mods`.
fn answer_mod_question(state: &mut PreviewCityState, action: RegionAction, id: &str) -> Applied {
    let question = &mut state.snapshot.region.mod_confirm;
    if !question.as_ref().is_some_and(|q| format!("{}/{}", q.owner, q.id) == id) {
        return Applied::done(format!("no mod asks {id}: nothing to answer"));
    }
    *question = None;
    let yes = action == RegionAction::ModConfirmYes;
    Applied::done(format!("handed to the mod: {id} answered {}", if yes { "yes" } else { "no" }))
}

/// A new backup of the region as it is now, newest first.
fn add_backup(state: &mut PreviewCityState) {
    state.world.serial += 1;
    let date = &state.snapshot.date;
    let made = format!("{:04}-{:02}-{:02} 12:00:{:02}", date.year, date.month, date.day, state.world.serial % 60);
    let tiles = state.snapshot.region.tiles.rsplit(" on ").next().unwrap_or_default().to_owned();
    let entry = RegionBackupEntry { id: format!("b{}", state.world.serial + 100), made, tiles };
    state.snapshot.region.backups.insert(0, entry);
}

/// Puts the dialogs' state into the snapshot. Game ref: `region.rs` `Mega::fill`, `Restore::fill`.
pub(super) fn fill(state: &mut PreviewCityState) {
    let (world, region) = (&state.world, &mut state.snapshot.region);
    region.large_city_available = world.large_city_running;
    region.large_confirm_open = world.mega.open && (region.large_city_available || world.mega.running());
    region.giant_working = world.mega.running();
    region.giant_error.clone_from(&world.mega.error);
    region.has_backups = !region.backups.is_empty();
    region.restore_open =
        world.restore.open && (region.has_backups || world.restore.running() || !world.restore.error.is_empty());
    region.restore_working = world.restore.running();
    region.restore_error.clone_from(&world.restore.error);
}

/// Counts `job` down by `dt`; true when its time is up now.
fn count_down(job: &mut super::Job, dt: f32) -> bool {
    let Some(left) = &mut job.left else { return false };
    *left -= dt;
    if *left > 0.0 {
        return false;
    }
    job.left = None;
    true
}

/// Counts the running jobs down and finishes the ones whose time is up; the region's "saved" note goes too. True
/// when the snapshot changed.
pub(super) fn advance_jobs(state: &mut PreviewCityState, dt: f32) -> bool {
    let mut changed = false;
    if count_down(&mut state.world.mega, dt) {
        if std::mem::take(&mut state.world.fail_next) {
            "the region could not be backed up: preview failure".clone_into(&mut state.world.mega.error);
        } else {
            add_backup(state);
            state.snapshot.region.is_large_city = true;
            state.world.mega.open = false;
        }
        changed = true;
    }
    if count_down(&mut state.world.restore, dt) {
        let target = std::mem::take(&mut state.world.restore.target);
        let made = state.snapshot.region.backups.iter().find(|b| b.id == target).map(|b| b.made.clone());
        match made {
            Some(made) if !std::mem::take(&mut state.world.fail_next) => {
                add_backup(state);
                state.world.restore.open = false;
                let text = state.text("restored").replace("{made}", &made);
                state.toast("info", text);
            }
            Some(_) => "the backup could not be restored: preview failure".clone_into(&mut state.world.restore.error),
            None => state.world.restore.error = format!("the backup could not be restored: no backup {target}"),
        }
        changed = true;
    }
    if count_down(&mut state.world.compat, dt) {
        let failed = std::mem::take(&mut state.world.fail_next);
        let (region, made) = (state.snapshot.region.name.clone(), state.snapshot.date.label.clone());
        if let Some(prompt) = &mut state.snapshot.compat.prompt {
            if failed {
                "failed".clone_into(&mut prompt.phase);
                "preview failure: the disk is full".clone_into(&mut prompt.error);
            } else {
                "done".clone_into(&mut prompt.phase);
                prompt.destination = format!("RegionBackups/{region} {made}");
            }
        }
        changed = true;
    }
    if state.snapshot.region.saved {
        state.world.saved_left -= dt;
        if state.world.saved_left <= 0.0 {
            state.snapshot.region.saved = false;
            changed = true;
        }
    }
    if changed {
        fill(state);
    }
    changed
}

/// The save-compatibility question the game asks before a city of the region is entered while mods that change
/// saves are on; answering it enters the city `city` (when not empty). The mods it names are the ones `mods` says
/// break original saves (their manifest's `breaks_original_saves`), never a fixed list.
pub fn ask_compat(state: &mut PreviewCityState, city: &str, mods: &dyn ModCatalog) {
    let table = strings(state.world.locale);
    state.snapshot.compat.prompt = Some(CompatPrompt {
        phase: "ask".to_owned(),
        region: state.snapshot.region.name.clone(),
        mods: mods.breaking_original_saves().into_iter().map(|id| table.mod_name(&id).unwrap_or(id)).collect(),
        size: "412 MB".to_owned(),
        entering: !city.is_empty(),
        ..CompatPrompt::default()
    });
    city.clone_into(&mut state.world.compat.target);
    state.world.compat.open = true;
}

/// Closes the compatibility question and enters the city it held up, if any.
fn close_compat(state: &mut PreviewCityState, enter_city: bool) -> Applied {
    state.snapshot.compat.prompt = None;
    state.world.compat.open = false;
    let target = std::mem::take(&mut state.world.compat.target);
    if enter_city && !target.is_empty() {
        let applied = play(state, &target);
        fill(state);
        return applied;
    }
    Applied::done("compatibility question closed")
}

/// `compat.act(action)`. Game ref: `compat.rs` `answer`: Remember, Backup, Skip and Cancel answer the question (or
/// a failed backup); Continue follows a finished backup; a copy under way is not dismissed.
pub(super) fn compat_act(state: &mut PreviewCityState, action: CompatAction) -> Applied {
    if action == CompatAction::Dismiss {
        state.snapshot.compat.notice = None;
        return Applied::done("notice dismissed");
    }
    let Some(prompt) = &mut state.snapshot.compat.prompt else {
        return Applied::done("no compatibility question: logged");
    };
    let open = prompt.phase == "ask" || prompt.phase == "failed";
    match action {
        CompatAction::Remember if open => {
            prompt.remember = !prompt.remember;
            Applied::done(if prompt.remember { "the answer will be remembered" } else { "not remembered" })
        }
        CompatAction::Backup if open => {
            "working".clone_into(&mut prompt.phase);
            prompt.error.clear();
            state.world.compat.left = Some(COMPAT_SECONDS);
            Applied::done("backing the region up")
        }
        CompatAction::Skip if open => close_compat(state, true),
        CompatAction::Cancel if open => close_compat(state, false),
        CompatAction::Proceed if prompt.phase == "done" => close_compat(state, true),
        _ => Applied::done(format!("compat.act({action:?}) in phase {}: nothing changed", prompt.phase)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{COMPAT_SECONDS, JOB_SECONDS, SAVED_SECONDS};
    use super::*;
    use crate::mods::SampleMods;
    use avenue_ui::UiCall;
    use avenue_ui::call::GameCommand;

    fn region() -> (PreviewCityState, SampleMods) {
        let mut state = PreviewCityState::sample();
        show_region(&mut state);
        (state, SampleMods::new())
    }

    fn act_on(state: &mut PreviewCityState, mods: &mut SampleMods, action: RegionAction, id: &str) -> Applied {
        state.apply(&UiCall::RegionAct { action, id: id.into() }, mods)
    }

    /// Picking a city shows its card; playing the city the player left puts it back as it was; playing another
    /// opens that one; unclaimed land is found by a click on the map and founding a city there enters God mode.
    #[test]
    fn region_pick_play_found_exit() {
        let (mut state, mut mods) = region();
        assert_eq!(state.snapshot.scene, "region");
        act_on(&mut state, &mut mods, RegionAction::Pick, "northgate");
        let picked = state.snapshot.region.picked.clone().expect("a card");
        assert_eq!((picked.city.as_str(), picked.name.as_str()), ("northgate", "Northgate"));
        assert!(picked.population > 0 && picked.mix.len() == 3);
        act_on(&mut state, &mut mods, RegionAction::Unpick, "");
        assert!(state.snapshot.region.picked.is_none());
        state.snapshot.funds.balance = 4242;
        state.world.city_kept.as_mut().unwrap().funds.balance = 4242;
        act_on(&mut state, &mut mods, RegionAction::Play, "big-city");
        assert_eq!(state.snapshot.scene, "city");
        assert_eq!(state.snapshot.city.name, "Big City");
        assert_eq!(state.snapshot.funds.balance, 4242, "the city as it was left");
        state.apply(&UiCall::GameCommand(GameCommand::ExitRegion), &mut mods);
        act_on(&mut state, &mut mods, RegionAction::Play, "northgate");
        assert_eq!(state.snapshot.scene, "city");
        assert_eq!(state.snapshot.city.name, "Northgate");
        assert!(state.snapshot.city.established && state.snapshot.city.mode == "mayor");
        state.apply(&UiCall::GameCommand(GameCommand::ExitRegion), &mut mods);
        assert!(state.world_click(40.0, 860.0), "open land far from every city");
        let land = state.snapshot.region.picked.clone().expect("unclaimed land");
        assert!(land.city.is_empty() && !land.text.is_empty());
        act_on(&mut state, &mut mods, RegionAction::Found, "");
        assert_eq!(state.snapshot.scene, "city");
        assert!(!state.snapshot.city.established && state.snapshot.city.mode == "god");
        // Founding it and going back puts the new city on the map where its land was.
        state.apply(&UiCall::CitySetMode(avenue_ui::call::CityMode::Mayor), &mut mods);
        state.apply(&UiCall::ModalAnswer(1), &mut mods);
        let cities = state.snapshot.region.cities.len();
        state.apply(&UiCall::GameCommand(GameCommand::ExitRegion), &mut mods);
        assert_eq!(state.snapshot.region.cities.len(), cities + 1);
        let founded = state.snapshot.region.cities.last().unwrap();
        assert_eq!((founded.x, founded.y), (land.x, land.y));
    }

    /// A click near a city's spot picks the city.
    #[test]
    fn a_click_on_a_city_picks_it() {
        let (mut state, _) = region();
        let big = state.snapshot.region.cities.iter().find(|c| c.id == "big-city").cloned().unwrap();
        assert!(state.world_click(big.x + 10.0, big.y - 10.0));
        assert_eq!(state.snapshot.region.picked.as_ref().map(|p| p.city.as_str()), Some("big-city"));
    }

    /// Abandoning asks the game's own question first; only its second answer takes the city off the map.
    #[test]
    fn abandon_asks_then_removes() {
        let (mut state, mut mods) = region();
        let before = state.snapshot.region.population;
        let northgate = state.snapshot.region.cities.iter().find(|c| c.id == "northgate").cloned().unwrap();
        act_on(&mut state, &mut mods, RegionAction::Abandon, "northgate");
        let modal = state.snapshot.modal.clone().expect("the question");
        assert_eq!(modal.title, "Abandon Northgate?");
        assert_eq!(modal.buttons, ["Cancel", "Abandon"]);
        state.apply(&UiCall::ModalAnswer(0), &mut mods);
        assert!(state.snapshot.region.cities.iter().any(|c| c.id == "northgate"));
        act_on(&mut state, &mut mods, RegionAction::Abandon, "northgate");
        state.apply(&UiCall::ModalAnswer(1), &mut mods);
        assert!(state.snapshot.region.cities.iter().all(|c| c.id != "northgate"));
        assert!(state.snapshot.region.picked.is_none() && state.snapshot.modal.is_none());
        assert_eq!(state.snapshot.region.population, before - northgate.population);
    }

    /// The conversion is offered only while the Giant City mod runs; it asks, runs for a while (no answer while it
    /// does), then the region is one mega city with one more backup. A failure is shown in the dialog.
    #[test]
    fn mega_city_flow() {
        let (mut state, mut mods) = region();
        act_on(&mut state, &mut mods, RegionAction::MegaCity, "");
        assert!(!state.snapshot.region.large_confirm_open, "the mod is not running");
        state.set_large_city(true);
        assert!(state.snapshot.region.large_city_available);
        act_on(&mut state, &mut mods, RegionAction::MegaCity, "");
        assert!(state.snapshot.region.large_confirm_open);
        act_on(&mut state, &mut mods, RegionAction::MegaCityCancel, "");
        assert!(!state.snapshot.region.large_confirm_open);
        let backups = state.snapshot.region.backups.len();
        act_on(&mut state, &mut mods, RegionAction::MegaCity, "");
        act_on(&mut state, &mut mods, RegionAction::MegaCityConfirm, "");
        assert!(state.snapshot.region.giant_working && state.snapshot.region.large_confirm_open);
        act_on(&mut state, &mut mods, RegionAction::MegaCityCancel, "");
        assert!(state.snapshot.region.giant_working, "a conversion under way is not cancelled");
        assert!(state.advance(JOB_SECONDS * 0.5) || state.snapshot.region.giant_working);
        assert!(state.snapshot.region.giant_working);
        assert!(state.advance(JOB_SECONDS));
        let shown = &state.snapshot.region;
        assert!(shown.is_large_city && !shown.giant_working && !shown.large_confirm_open);
        assert_eq!(shown.backups.len(), backups + 1);
        act_on(&mut state, &mut mods, RegionAction::MegaCity, "");
        assert!(!state.snapshot.region.large_confirm_open, "a mega city is not converted again");

        let (mut state, mut mods) = region();
        state.set_large_city(true);
        state.world.fail_next = true;
        act_on(&mut state, &mut mods, RegionAction::MegaCity, "");
        act_on(&mut state, &mut mods, RegionAction::MegaCityConfirm, "");
        state.advance(JOB_SECONDS + 0.1);
        let shown = &state.snapshot.region;
        assert!(!shown.is_large_city && shown.large_confirm_open && !shown.giant_working);
        assert!(shown.giant_error.starts_with("the region could not be backed up"));
        assert!(!state.world.fail_next, "only the next job fails");
    }

    /// A restore takes a backup's id, runs for a while and keeps the region as it was as a new backup; while it runs
    /// the conversion and every call that changes the region wait. An unknown backup fails in the dialog.
    #[test]
    fn restore_flow_and_exclusion() {
        let (mut state, mut mods) = region();
        state.set_large_city(true);
        act_on(&mut state, &mut mods, RegionAction::RestoreBackup, "");
        assert!(state.snapshot.region.restore_open);
        act_on(&mut state, &mut mods, RegionAction::RestoreBackupCancel, "");
        assert!(!state.snapshot.region.restore_open);
        act_on(&mut state, &mut mods, RegionAction::RestoreBackup, "");
        act_on(&mut state, &mut mods, RegionAction::RestoreBackupConfirm, "b1");
        assert!(state.snapshot.region.restore_working);
        let waits = act_on(&mut state, &mut mods, RegionAction::Delete, "");
        assert!(waits.wired && waits.effect.contains("waits"));
        assert_eq!(state.snapshot.region.regions.len(), 4, "nothing deleted");
        act_on(&mut state, &mut mods, RegionAction::MegaCity, "");
        act_on(&mut state, &mut mods, RegionAction::MegaCityConfirm, "");
        assert!(!state.snapshot.region.giant_working, "never while a restore runs");
        act_on(&mut state, &mut mods, RegionAction::MegaCityCancel, "");
        state.advance(JOB_SECONDS + 0.1);
        let shown = &state.snapshot.region;
        assert!(!shown.restore_open && !shown.restore_working && shown.restore_error.is_empty());
        assert_eq!(shown.backups.len(), 3, "the region as it was is kept");
        assert!(state.snapshot.toasts.last().is_some_and(|t| t.text.contains("2026-12-05 08:00:00")));

        act_on(&mut state, &mut mods, RegionAction::RestoreBackup, "");
        act_on(&mut state, &mut mods, RegionAction::RestoreBackupConfirm, "nope");
        state.advance(JOB_SECONDS + 0.1);
        assert!(state.snapshot.region.restore_open);
        assert!(state.snapshot.region.restore_error.starts_with("the backup could not be restored"));
    }

    /// A mod's question goes away once answered, yes or no, and an answer to a question nobody asks changes nothing.
    #[test]
    fn a_mod_question_is_answered_once() {
        let (mut state, mut mods) = region();
        let question =
            avenue_ui::state::RegionModConfirm { id: "sure".into(), owner: "a_mod".into(), text: "?".into() };
        state.snapshot.region.mod_confirm = Some(question.clone());
        let stale = act_on(&mut state, &mut mods, RegionAction::ModConfirmYes, "b_mod/sure");
        assert!(stale.effect.contains("nothing to answer"), "{}", stale.effect);
        assert!(state.snapshot.region.mod_confirm.is_some(), "another mod's answer leaves the question");
        let answered = act_on(&mut state, &mut mods, RegionAction::ModConfirmNo, "a_mod/sure");
        assert_eq!(answered.effect, "handed to the mod: a_mod/sure answered no");
        assert!(state.snapshot.region.mod_confirm.is_none());
        let again = act_on(&mut state, &mut mods, RegionAction::ModConfirmYes, "a_mod/sure");
        assert!(again.effect.contains("nothing to answer"), "{}", again.effect);
        state.snapshot.region.mod_confirm = Some(question);
        act_on(&mut state, &mut mods, RegionAction::ModConfirmYes, "a_mod/sure");
        assert!(state.snapshot.region.mod_confirm.is_none());
    }

    /// What the game's region view cannot do is reported as not run; the toggles, saving, opening and making
    /// regions are run.
    #[test]
    fn unwired_region_calls_report_unwired() {
        let (mut state, mut mods) = region();
        assert!(!act_on(&mut state, &mut mods, RegionAction::Rename, "x").wired);
        assert!(!act_on(&mut state, &mut mods, RegionAction::RenameCity, "x").wired);
        assert!(act_on(&mut state, &mut mods, RegionAction::Options, "").wired);
        let names = state.snapshot.region.show_names;
        act_on(&mut state, &mut mods, RegionAction::ToggleNames, "");
        assert_eq!(state.snapshot.region.show_names, !names);
        let borders = state.snapshot.region.show_borders;
        act_on(&mut state, &mut mods, RegionAction::ToggleBorders, "");
        assert_eq!(state.snapshot.region.show_borders, !borders);
        act_on(&mut state, &mut mods, RegionAction::Save, "");
        assert!(state.snapshot.region.saved);
        state.advance(SAVED_SECONDS + 0.1);
        assert!(!state.snapshot.region.saved);
        act_on(&mut state, &mut mods, RegionAction::Open, "timbervale");
        assert_eq!(state.snapshot.region.name, "Timbervale");
        assert!(state.snapshot.region.regions.iter().find(|r| r.id == "timbervale").unwrap().current);
        act_on(&mut state, &mut mods, RegionAction::New, "");
        assert_eq!(state.snapshot.region.regions.len(), 5);
        assert!(state.snapshot.region.regions.last().unwrap().current);
        act_on(&mut state, &mut mods, RegionAction::Delete, "");
        assert_eq!(state.snapshot.region.regions.len(), 4);
        assert_eq!(state.snapshot.region.regions.iter().filter(|r| r.current).count(), 1);
    }

    /// The compatibility question names the running mods whose manifest says saves made with them no longer open in
    /// the original game, in the player's language, and no other.
    #[test]
    fn compat_prompt_names_the_mods_that_break_original_saves() {
        let (mut state, mut mods) = region();
        let named = |state: &PreviewCityState| state.snapshot.compat.prompt.as_ref().unwrap().mods.clone();
        ask_compat(&mut state, "", &mods);
        assert_eq!(named(&state), vec!["Giant City".to_owned(), "Community Fixes".to_owned()]);
        for (id, breaks) in [("sample_c", false), ("sample_d", false), ("traffic_tint", true)] {
            mods.set_breaks_original_saves(id, breaks).unwrap();
        }
        mods.set_breaks_original_saves("sample_b", true).unwrap();
        ask_compat(&mut state, "", &mods);
        assert_eq!(named(&state), vec!["Traffic Tint".to_owned()], "a mod not running is not named");
    }

    /// The compatibility question: Remember flips, the backup runs and then Continue enters the city; Cancel stays
    /// in the region; going on without a backup enters at once; a failed backup offers the answers again.
    #[test]
    fn compat_prompt_walks_its_phases() {
        let (mut state, mut mods) = region();
        let compat = |state: &mut PreviewCityState, mods: &mut SampleMods, action| {
            state.apply(&UiCall::CompatAct(action), mods);
        };
        let phase = |state: &PreviewCityState| state.snapshot.compat.prompt.as_ref().map(|p| p.phase.clone());
        ask_compat(&mut state, "northgate", &mods);
        assert_eq!(phase(&state).as_deref(), Some("ask"));
        assert!(state.snapshot.compat.prompt.as_ref().unwrap().entering);
        compat(&mut state, &mut mods, CompatAction::Remember);
        assert!(state.snapshot.compat.prompt.as_ref().unwrap().remember);
        compat(&mut state, &mut mods, CompatAction::Proceed);
        assert_eq!(phase(&state).as_deref(), Some("ask"), "nothing to go on from yet");
        compat(&mut state, &mut mods, CompatAction::Backup);
        assert_eq!(phase(&state).as_deref(), Some("working"));
        compat(&mut state, &mut mods, CompatAction::Cancel);
        assert_eq!(phase(&state).as_deref(), Some("working"), "a copy under way is not dismissed");
        state.advance(COMPAT_SECONDS + 0.1);
        assert_eq!(phase(&state).as_deref(), Some("done"));
        assert!(!state.snapshot.compat.prompt.as_ref().unwrap().destination.is_empty());
        compat(&mut state, &mut mods, CompatAction::Proceed);
        assert!(state.snapshot.compat.prompt.is_none());
        assert_eq!((state.snapshot.scene.as_str(), state.snapshot.city.name.as_str()), ("city", "Northgate"));

        let (mut state, mut mods) = region();
        ask_compat(&mut state, "northgate", &mods);
        compat(&mut state, &mut mods, CompatAction::Cancel);
        assert!(state.snapshot.compat.prompt.is_none() && state.snapshot.scene == "region");
        ask_compat(&mut state, "northgate", &mods);
        state.world.fail_next = true;
        compat(&mut state, &mut mods, CompatAction::Backup);
        state.advance(COMPAT_SECONDS + 0.1);
        assert_eq!(phase(&state).as_deref(), Some("failed"));
        assert!(!state.snapshot.compat.prompt.as_ref().unwrap().error.is_empty());
        compat(&mut state, &mut mods, CompatAction::Skip);
        assert!(state.snapshot.compat.prompt.is_none());
        assert_eq!(state.snapshot.city.name, "Northgate");

        state.snapshot.compat.notice =
            Some(avenue_ui::state::CompatNotice { kind: "warn".into(), title: "t".into(), text: "x".into() });
        compat(&mut state, &mut mods, CompatAction::Dismiss);
        assert!(state.snapshot.compat.notice.is_none());
    }
}
