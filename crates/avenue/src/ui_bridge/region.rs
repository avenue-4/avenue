//! The region view: its state (`region`) and calls (`region.act`).
//!
//! - The strip: the region's name, how many of its tiles hold a founded city, and the population and jobs summed
//!   over its cities, as the classic population counter sums them.
//! - The tags: one per city the classic map writes a name on (founded cities and tutorial cities), at that spot.
//! - The card: the tile the player picked (the one the classic map puts its signpost on), with its city's figures or
//!   the offer to found one.
//! - `showNames` and `showBorders` are the classic display buttons' state; the borders are the map's own grid.
//! - The calls go through the classic region buttons' commands, so the game asks its own questions (the new
//!   region's name and land, abandoning a city) in its own dialogs.
//!
//! - The backups (Avenue-only, while the region has one): `restoreBackup` opens the list, and
//!   `restoreBackupConfirm(id)` copies that backup beside the region on a thread of its own, then puts it in the
//!   region's place and reads the region again (the region as it was is kept as a new backup first).
//! - The classic region panel gets the same way in ([`install_classic_extras`]): its own push button, asking
//!   in the game's own dialogs, and running the same restore as the HUD.
//!
//! While the HUD is up the classic map leaves out its city and mayor names (the tags stand in for them; the map's
//! own `hosted_labels` flag) and its signposts stay hidden; the grid and the picked tile's tint are the map's own.
//! [`give_back`] turns everything on again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use av_iface::prelude::ctx;
use av_iface::{NationInterface, RegionInterface, RegionalCityInterface};
use av_ui::region_view::RegionViewCity;
use av_ui::win_region_screen::{RegionPanelButton, RegionPanelExtras, WinRegionScreen};
use av_ui::win_region_view::WinRegionView;
use av_win::controls::btn::{self, WinBtnInterface};
use av_win::win::WinInterface;
use avenue_ui::state::{RegionBackupEntry, RegionCity, RegionEntry, RegionPick, RegionState};
use avenue_ui::{GameCommand, RegionAction, UiCall, UiStateSnapshot};
use framework::cast::*;
use framework::string::EngineString;
use sound::radio::radio::Radio;

use super::classic::region_signposts;
use super::compat::{RegionBackup, StagedRestore};
use super::game::rating_score;

/// Frames between two full reads of the region; picking a tile, a toggle or a new screen reads it at once.
const SLOW_FRAMES: u32 = 30;
/// How long the strip says the region was saved.
const SAVED_FOR: Duration = Duration::from_secs(2);

/// The command code the classic region buttons send, and the parameter of each button.
const REGION_COMMAND: u32 = 678_582_774;
const PLAY_SELECTED: u64 = 0x4a56_0000;
const ABANDON_SELECTED: u64 = 0x4a56_0003;
const NEW_REGION: u64 = 710_606_848;
const TOGGLE_NAMES: u64 = 3_395_092_194;
/// The command code of the classic display toggles, and the borders toggle's parameter.
const DISPLAY_COMMAND: u32 = 678_582_775;
const TOGGLE_BORDERS: u64 = 3_931_805_414;
/// The classic toggle buttons whose state those commands read.
const NAMES_BUTTON: u32 = 0xca5c_fee2;
const BORDERS_BUTTON: u32 = 0xea5a_96e6;

/// How long a city's last-played month is trusted before its save file is looked at again.
const PLAYED_FOR: Duration = Duration::from_secs(10);
thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    /// The last-played month of a save file, and when it was read.
    static PLAYED: RefCell<HashMap<PathBuf, (Instant, String)>> = RefCell::new(HashMap::new());
    /// The restore dialog and the restore it started.
    static RESTORE: RefCell<Restore> = RefCell::new(Restore::default());
    /// What the classic panel has to tell the player in the game's own dialog: a title and a text.
    static NOTICE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// What the open region's folder holds on disk.
    static DISK: RefCell<DiskLook> = RefCell::new(DiskLook::default());
}

/// The restore dialog: open or not, the restore running, why the last one failed, and the backups last listed
/// (newest first).
#[derive(Default)]
struct Restore {
    open: bool,
    job: Option<RestoreJob>,
    error: String,
    listed: Vec<RegionBackup>,
}

/// A restore running: the copy of the backup beside the region, on its own thread, up to
/// [`super::compat::finish_restore`].
struct RestoreJob {
    region_dir: PathBuf,
    done: Receiver<io::Result<StagedRestore>>,
}

/// How often, at most, live play looks at when the backups folder and the region's folder last changed.
const DISK_CHECK_EVERY: Duration = Duration::from_secs(1);
/// How long live play trusts a listing whose folders did not change (for a disk that keeps coarse times).
const DISK_TRUSTED_FOR: Duration = Duration::from_secs(10);

/// When the backups folder and the region's folder last changed.
type DiskStamps = (Option<SystemTime>, Option<SystemTime>);

/// What [`DiskLook`] reads from the disk.
trait Disk {
    /// When the backups folder and the region folder `dir` last changed.
    fn stamps(&self, dir: &Path) -> DiskStamps;
    /// The backups of the region folder `dir`, newest first.
    fn backups(&self, dir: &Path) -> Vec<RegionBackup>;
}

/// The disk itself.
struct RealDisk;

impl Disk for RealDisk {
    fn stamps(&self, dir: &Path) -> DiskStamps {
        let changed = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
        (super::compat::backups_root().ok().as_deref().and_then(changed), changed(dir))
    }
    fn backups(&self, dir: &Path) -> Vec<RegionBackup> {
        super::compat::list_region_backups(dir).unwrap_or_default()
    }
}

/// What the open region's folder holds on disk for the region screens: its backups.
/// Listing the backups reads every backup folder, so live play reads them again only when the backups folder or the
/// region's folder changed (their times are looked at once a second at most), when another region opens, after a
/// job ended, and every [`DISK_TRUSTED_FOR`]. A deterministic run reads the disk each time it is asked.
#[derive(Default)]
struct DiskLook {
    dir: Option<PathBuf>,
    stamps: DiskStamps,
    checked: Option<Instant>,
    listed: Option<Instant>,
    backups: Vec<RegionBackup>,
}

impl DiskLook {
    /// Brings what is known of the region folder `dir` up to date at `now`; true when the disk was read again.
    fn look(&mut self, dir: Option<&Path>, now: Instant, disk: &dyn Disk) -> bool {
        let Some(dir) = dir else {
            let had = self.dir.is_some();
            *self = DiskLook::default();
            return had;
        };
        let same = !framework::clock::deterministic() && self.dir.as_deref() == Some(dir);
        if same && self.checked.is_some_and(|at| now.duration_since(at) < DISK_CHECK_EVERY) {
            return false;
        }
        let stamps = disk.stamps(dir);
        self.checked = Some(now);
        if same && stamps == self.stamps && self.listed.is_some_and(|at| now.duration_since(at) < DISK_TRUSTED_FOR) {
            return false;
        }
        self.dir = Some(dir.to_owned());
        self.stamps = stamps;
        self.listed = Some(now);
        self.backups = disk.backups(dir);
        true
    }

    /// The next look reads the disk again (a job changed the region or made a backup).
    fn forget(&mut self) {
        self.dir = None;
    }
}

/// Brings [`DISK`] up to date for the region folder `dir`, and the backups the restore offers with it.
fn look_at_disk(dir: Option<&Path>) {
    let backups = DISK.with_borrow_mut(|disk| disk.look(dir, Instant::now(), &RealDisk).then(|| disk.backups.clone()));
    if let Some(backups) = backups {
        RESTORE.with_borrow_mut(|restore| restore.listed = backups);
    }
}

/// The next [`look_at_disk`] reads the disk again.
fn forget_disk() {
    DISK.with_borrow_mut(DiskLook::forget);
}

/// The region as last read, with every point in the map's own space (before its scroll).
#[derive(Default)]
struct Cache {
    key: Option<Key>,
    frames: u32,
    state: RegionState,
    saved: Option<Instant>,
    /// The region's name and its population when it was first read: growth is the change since.
    baseline: Option<(String, i64)>,
}

/// What the state was read for: when any of it changes the region is read again at once.
#[derive(Clone, PartialEq)]
struct Key {
    screen: usize,
    picked: Option<usize>,
    labels_mode: i32,
    grid: bool,
    tiles: usize,
}

// ---- State -----------------------------------------------------------------------------------------------------------

/// Fills `scene` and `region` (and whether the radio plays). `origin` is where the map's corner is in the HUD's
/// coordinates. Runs every frame: the region itself is read when something changed and twice a second.
pub(super) fn read(screen: &Rc<WinRegionScreen>, origin: (f32, f32), snap: &mut UiStateSnapshot) {
    "region".clone_into(&mut snap.scene);
    super::media::read_radio(&mut snap.radio);
    super::media::read_settings(snap);
    let Some(view) = screen.region_view.borrow().clone() else { return };
    let key = Key {
        screen: Rc::as_ptr(screen).addr(),
        picked: screen.signpost_active().then(|| view.get_selected_city().map_or(0, |c| Rc::as_ptr(&c).addr())),
        labels_mode: screen.labels_mode(),
        grid: view.grid(),
        tiles: screen.cities.borrow().len(),
    };
    let (dx, dy) = (origin.0 - view.scroll_x().to_f32_lossy(), origin.1 - view.scroll_y().to_f32_lossy());
    CACHE.with_borrow_mut(|cache| {
        cache.frames = cache.frames.wrapping_add(1);
        if cache.key.as_ref() != Some(&key) || cache.frames % SLOW_FRAMES == 0 {
            look_at_disk(active_region_dir().as_deref());
            let mut state = gather(screen, &view);
            let base = match &cache.baseline {
                Some((name, population)) if *name == state.name => *population,
                _ => {
                    cache.baseline = Some((state.name.clone(), state.population));
                    state.population
                }
            };
            state.growth = state.population - base;
            cache.state = state;
            cache.key = Some(key);
        }
        let mut region = cache.state.clone();
        for city in &mut region.cities {
            city.x += dx;
            city.y += dy;
        }
        if let Some(picked) = &mut region.picked {
            picked.x += dx;
            picked.y += dy;
        }
        region.saved = cache.saved.is_some_and(|at| at.elapsed() < SAVED_FOR);
        snap.region = region;
    });
    poll_jobs();
    snap.region.large_city_available = false;
    RESTORE.with_borrow(|restore| restore.fill(&mut snap.region));
    av_mods::site::with_mods(|mods| {
        let ui = mods.ui_state();
        fill_mod_slots(ui.region_buttons(), ui.pending_confirms(), ui.region_progress(), &mut snap.region);
    });
}

/// Fills the region's mod slots: the buttons the running mods placed on the region view, the oldest question one of
/// them asks, and the progress of their region tasks.
fn fill_mod_slots(
    buttons: &[av_mods::Owned<av_mods::RegionButtonSpec>],
    confirms: &[av_mods::Owned<av_mods::ConfirmSpec>],
    progress: &[av_mods::Owned<av_mods::RegionProgress>],
    region: &mut RegionState,
) {
    region.region_mod_buttons = buttons
        .iter()
        .map(|b| avenue_ui::state::RegionModButton {
            id: b.spec.id.clone(),
            owner: b.owner.as_str().to_owned(),
            label: b.spec.label.clone(),
            enabled: b.spec.enabled,
        })
        .collect();
    region.mod_confirm = confirms.first().map(|c| avenue_ui::state::RegionModConfirm {
        id: c.spec.id.clone(),
        owner: c.owner.as_str().to_owned(),
        text: c.spec.text.clone(),
    });
    region.mod_progress = progress
        .iter()
        .map(|p| avenue_ui::state::RegionModProgress {
            id: p.spec.id.clone(),
            owner: p.owner.as_str().to_owned(),
            done: p.spec.done,
            total: p.spec.total,
        })
        .collect();
}

/// Lets a restore that finished take effect. True when the region on disk changed: it is read again.
fn poll_jobs() -> bool {
    let changed = RESTORE.with_borrow_mut(Restore::poll);
    if changed {
        CACHE.with_borrow_mut(|cache| cache.key = None);
    }
    changed
}

impl Restore {
    /// What the HUD shows: the way in while the region has a backup, and the dialog once asked.
    fn fill(&self, region: &mut RegionState) {
        region.has_backups = !self.listed.is_empty();
        region.backups = self
            .listed
            .iter()
            .map(|b| RegionBackupEntry { id: b.id.clone(), made: b.made.clone(), tiles: tiles_word(b.tiles) })
            .collect();
        region.restore_open = self.open && (region.has_backups || self.job.is_some() || !self.error.is_empty());
        region.restore_working = self.job.is_some();
        region.restore_error.clone_from(&self.error);
    }

    /// Lists the backups of the region at `dir` again (none without a region or a backups folder).
    fn relist(&mut self, dir: Option<&Path>) {
        self.listed = dir.and_then(|dir| super::compat::list_region_backups(dir).ok()).unwrap_or_default();
    }

    fn ask(&mut self) {
        if self.job.is_none() {
            self.open = true;
            self.error.clear();
        }
    }

    fn cancel(&mut self) {
        if self.job.is_none() {
            self.open = false;
            self.error.clear();
        }
    }

    /// Starts copying the open region's backup `id` beside it, on a thread of its own.
    fn confirm(&mut self, id: &str) {
        if self.job.is_some() {
            return;
        }
        let Some(region_dir) = active_region_dir() else { return };
        let (sender, done) = channel();
        let (dir, id) = (region_dir.clone(), id.to_owned());
        let started = std::thread::Builder::new().name("region-restore".to_owned()).spawn(move || {
            // A closed channel means the game is quitting; there is nobody to tell.
            let _ = sender.send(super::compat::stage_restore(&dir, &id));
        });
        match started {
            Ok(_) => {
                self.open = true;
                self.error.clear();
                self.job = Some(RestoreJob { region_dir, done });
            }
            Err(error) => self.error = format!("the restore could not start: {error}"),
        }
    }

    /// Takes the copy once its thread is done and puts it in the region's place; true when the region on disk
    /// changed.
    fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        let result = match job.done.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err(io::Error::other("the restore stopped")),
        };
        let Some(job) = self.job.take() else { return false };
        forget_disk();
        let dir = job.region_dir;
        let finished = result.and_then(|staged| {
            if !crate::region_backup::holds_the_same_files(&staged.kept, &dir, "") {
                staged.discard();
                return Err(io::Error::other(
                    "the region changed while the backup was being copied (a city was saved), so nothing was \
                     restored; restore it again",
                ));
            }
            while_let_go(&dir, || super::compat::finish_restore(&dir, &staged))?;
            crate::log_line!(
                "avenue: region {} restored; as it was, it is kept in {}",
                dir.display(),
                staged.kept.display()
            );
            Ok(())
        });
        match finished {
            Ok(()) => {
                self.open = false;
                self.error.clear();
                self.relist(Some(&dir));
                true
            }
            Err(error) => {
                self.error = format!("the backup could not be restored: {error}");
                false
            }
        }
    }
}

/// `16 tiles`, `1 tile`.
fn tiles_word(tiles: usize) -> String {
    format!("{tiles} tile{}", if tiles == 1 { "" } else { "s" })
}

/// Whether a restore is running: nothing else may change the region meanwhile.
fn restore_busy() -> bool {
    RESTORE.with_borrow(|restore| restore.job.is_some())
}

/// Whether a restore is running.
fn region_busy() -> bool {
    restore_busy()
}

/// The folder of the open region.
fn active_region_dir() -> Option<PathBuf> {
    let nation = ctx().sc4().get_nation()?;
    let region = nation.get_active_region()?;
    region_dir(&*nation, &*region)
}

fn region_dir(nation: &dyn NationInterface, region: &dyn RegionInterface) -> Option<PathBuf> {
    let folder = region.get_directory_name().as_str().to_owned();
    (!folder.is_empty()).then(|| PathBuf::from(nation.get_region_directory().as_str()).join(folder))
}

/// Changes the region folder `dir` while the game has let go of the region, when it is the open one (the game writes
/// `region.ini` as it lets go); then the region is read again and its view rebuilt.
fn while_let_go<T, E>(dir: &Path, change: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let app = ctx().try_sc4();
    let active = app.as_ref().and_then(|app| app.get_nation()).and_then(|nation| {
        let region = nation.get_active_region()?;
        (region_dir(&*nation, &*region).as_deref() == Some(dir)).then_some(region)
    });
    if let Some(region) = &active {
        region.shutdown();
    }
    let changed = change();
    if let (Some(region), Some(app)) = (&active, &app) {
        region.init();
        app.request_go_to_region_view(false);
    }
    changed
}

/// Reads the region, its cities, the picked tile and the region list.
fn gather(screen: &WinRegionScreen, view: &WinRegionView) -> RegionState {
    let mut state =
        RegionState { show_names: screen.labels_mode() == 1, show_borders: view.grid(), ..RegionState::default() };
    let Some(nation) = ctx().sc4().get_nation() else { return state };
    let Some(region) = nation.get_active_region() else { return state };
    state.name = region.get_name().as_str().to_owned();
    let tiles = screen.cities.borrow().clone();
    let mut founded = 0;
    for tile in &tiles {
        let (x, y) = tile_position(tile);
        let Some(city) = region.get_city(x, y) else { continue };
        let population = i64::from(city.get_population());
        state.population += population;
        state.residential += population;
        state.commercial += i64::from(city.get_commercial_jobs());
        state.industrial += i64::from(city.get_industrial_jobs());
        if city.get_established() {
            founded += 1;
        }
        // A tag stands wherever the classic map writes a name: on founded cities and on every tutorial city.
        if !(city.get_established() || city.is_tutorial()) {
            continue;
        }
        let Some((ax, ay)) = anchor(tile) else { continue };
        state.cities.push(RegionCity { id: city_id(x, y), name: name_of(&*city), population, x: ax, y: ay });
    }
    state.tiles = tiles_label(founded, tiles.len());
    state.is_large_city = av_region::region::region::RegionImpl::concrete_of(&*region).is_some_and(|region| {
        let original = i32::try_from(framework::city_limits::ORIGINAL_MAX_REGION_UNITS).unwrap_or(i32::MAX);
        region.city_location_rects().iter().any(|city| city.width > original || city.height > original)
    });
    state.picked = picked(screen, view, &*nation, &*region);
    state.regions = regions(&*nation, founded);
    state
}

/// The card of the picked tile: none unless the classic map has one picked.
fn picked(
    screen: &WinRegionScreen,
    view: &WinRegionView,
    nation: &dyn NationInterface,
    region: &dyn RegionInterface,
) -> Option<RegionPick> {
    if !screen.signpost_active() {
        return None;
    }
    let tile = view.get_selected_city()?;
    let (x, y) = tile_position(&tile);
    let (ax, ay) = anchor(&tile)?;
    let size = tile_label(tile.byte_18);
    let mut pick = RegionPick { x: ax, y: ay, ..RegionPick::default() };
    match region.get_city(x, y) {
        Some(city) if city.get_established() => {
            pick.city = city_id(x, y);
            pick.name = name_of(&*city);
            let mut mayor = EngineString::new();
            city.get_mayor_name(&mut mayor);
            WinRegionView::filter_tutorial_mayor_name(&*city, &mut mayor);
            pick.sub = if mayor.as_str().is_empty() { size } else { format!("{size} · Mayor {}", mayor.as_str()) };
            pick.population = i64::from(city.get_population());
            pick.mix = mix(
                i64::from(city.get_population()),
                i64::from(city.get_commercial_jobs()),
                i64::from(city.get_industrial_jobs()),
            );
            pick.rating = rating_score(i32::from(city.get_mayor_rating().trunc::<i8>()));
            pick.funds = city.get_budget().round().trunc_sat::<i64>();
            pick.played = save_file(nation, region, &*city).map_or_else(String::new, |path| played(path));
        }
        Some(city) => {
            pick.name = name_of(&*city);
            pick.sub = size;
            "Not founded yet: it opens in God mode.".clone_into(&mut pick.text);
        }
        None => {
            "Unclaimed land".clone_into(&mut pick.name);
            pick.sub = size;
            "Nobody has founded a city here yet.".clone_into(&mut pick.text);
        }
    }
    Some(pick)
}

/// The month a save file was last written, read from the disk at most once every [`PLAYED_FOR`].
fn played(path: PathBuf) -> String {
    PLAYED.with_borrow_mut(|cache| {
        if let Some((at, text)) = cache.get(&path)
            && at.elapsed() < PLAYED_FOR
        {
            return text.clone();
        }
        let text = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map_or_else(String::new, |since| month_label(since.as_secs().cast_signed()));
        cache.insert(path, (Instant::now(), text.clone()));
        text
    })
}

fn regions(nation: &dyn NationInterface, founded: usize) -> Vec<RegionEntry> {
    let active = nation.get_active_region_index();
    (0..nation.get_region_count())
        .filter_map(|index| {
            let index = u32::try_from(index).ok()?;
            let region = nation.get_region(index)?;
            let id = region.get_directory_name().as_str().to_owned();
            let name = region.get_name().as_str().to_owned();
            let current = i64::from(index) == i64::from(active);
            Some(RegionEntry {
                name: if name.is_empty() { id.clone() } else { name },
                id,
                detail: if current { cities_label(founded) } else { String::new() },
                current,
            })
        })
        .collect()
}

/// The city's save file: the path the city keeps, under the region's folder when it is relative.
fn save_file(
    nation: &dyn NationInterface,
    region: &dyn RegionInterface,
    city: &dyn RegionalCityInterface,
) -> Option<PathBuf> {
    let mut path = EngineString::new();
    city.get_city_save_file_path(&mut path);
    let path = PathBuf::from(path.as_str());
    if path.as_os_str().is_empty() {
        return None;
    }
    if path.is_absolute() {
        return Some(path);
    }
    let folder = PathBuf::from(nation.get_region_directory().as_str()).join(region.get_directory_name().as_str());
    Some(folder.join(path))
}

/// A tile's position on the region's grid.
fn tile_position(tile: &RegionViewCity) -> (i32, i32) {
    (tile.f8.trunc::<u32>().cast_signed(), (tile.f8 >> 32).trunc::<u32>().cast_signed())
}

/// The point of a tile where the classic map writes its city's name (its picture's centre of mass), in the map's
/// own space; none for a tile without a picture.
fn anchor(tile: &RegionViewCity) -> Option<(f32, f32)> {
    let image = tile.image.as_ref()?;
    let area = image.get_buffer_area();
    let left = tile.x.floor();
    let top = tile.y.floor() - image.height().to_f32_lossy();
    let (cx, cy) = if tile.value_b8 == u64::MAX {
        ((area.right - area.left) / 2, (area.bottom - area.top) / 2)
    } else {
        (tile.value_b8.trunc::<u32>().cast_signed(), (tile.value_b8 >> 32).trunc::<u32>().cast_signed())
    };
    Some((left + cx.to_f32_lossy(), top + cy.to_f32_lossy()))
}

fn name_of(city: &dyn RegionalCityInterface) -> String {
    let mut name = EngineString::new();
    city.get_city_name(&mut name);
    name.as_str().to_owned()
}

fn radio() -> Option<Rc<Radio>> {
    crate::app::sound::engine().and_then(|e| e.radio.clone())
}

/// A city's id in the HUD: its tile's position on the region's grid.
fn city_id(x: i32, y: i32) -> String {
    format!("{x},{y}")
}

fn parse_city_id(id: &str) -> Option<(i32, i32)> {
    let (x, y) = id.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// `9 cities on 17 tiles`.
fn tiles_label(cities: usize, tiles: usize) -> String {
    format!("{} on {tiles} {}", cities_label(cities), if tiles == 1 { "tile" } else { "tiles" })
}

/// `1 city`, `9 cities`.
fn cities_label(cities: usize) -> String {
    format!("{cities} {}", if cities == 1 { "city" } else { "cities" })
}

/// The tile's size: the game keeps it as a power of two of the small tile's side, one kilometre.
fn tile_label(size_shift: u8) -> String {
    let side = 1u32 << size_shift.min(4);
    let size = match size_shift {
        0 => "Small",
        1 => "Medium",
        _ => "Large",
    };
    format!("{size} tile, {side}×{side} km")
}

/// Residents, commercial jobs and industrial jobs as whole percentages that add up to 100 (the largest remainders
/// get the points left over); empty when the city has none of them.
fn mix(residential: i64, commercial: i64, industrial: i64) -> Vec<i32> {
    let parts = [residential.max(0), commercial.max(0), industrial.max(0)];
    let total: i64 = parts.iter().sum();
    if total == 0 {
        return Vec::new();
    }
    let mut shares: Vec<i64> = parts.iter().map(|p| p * 100 / total).collect();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(parts[i] * 100 % total));
    let left = usize::try_from(100 - shares.iter().sum::<i64>()).unwrap_or(0);
    for &i in order.iter().take(left) {
        shares[i] += 1;
    }
    shares.into_iter().map(|s| s.trunc::<i32>()).collect()
}

/// `Sep 2015`: the month and year of a moment given in seconds since 1970 (UTC).
fn month_label(seconds: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // Days to a civil date in the proleptic Gregorian calendar, counted in eras of 400 years from 0000-03-01.
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let month = if march_month < 10 { march_month + 3 } else { march_month - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{} {year}", MONTHS[usize::try_from(month - 1).unwrap_or(0)])
}

// ---- Classic labels and signposts --------------------------------------------------------------------------------

/// The HUD stands over a region screen: the classic map leaves out its city and mayor names (the HUD's tags and card
/// stand in for them) and its signposts stay hidden, while it keeps drawing its grid and selection tint. Runs once,
/// as the HUD opens.
pub(super) fn take_over(screen: &WinRegionScreen) {
    if let Some(view) = screen.region_view.borrow().clone() {
        view.set_hosted_labels(true);
        view.set_hosted_selection_tint(false);
        if view.canvas.borrow().is_some() {
            view.invalidate_all_regions();
        }
    }
    hide_signposts(screen);
}

/// Right after a classic call: the signposts it put up stay off.
fn hide_signposts(screen: &WinRegionScreen) {
    for signpost in region_signposts(screen) {
        signpost.hide_window();
    }
}

/// The HUD closes over a region screen that is still up: the classic names and signposts come back as the
/// classic buttons left them.
pub(super) fn give_back(screen: &Rc<WinRegionScreen>) {
    if !super::region_screen().is_some_and(|live| Rc::ptr_eq(&live, screen)) {
        return;
    }
    let Some(view) = screen.region_view.borrow().clone() else { return };
    view.set_hosted_labels(false);
    if view.canvas.borrow().is_none() {
        return;
    }
    view.invalidate_all_regions();
    for signpost in region_signposts(screen) {
        signpost.show_window();
    }
}

// ---- Calls -------------------------------------------------------------------------------------------------------

/// Runs a call over the region; false when it is not one the region knows.
pub(super) fn run(screen: &Rc<WinRegionScreen>, call: &UiCall) -> bool {
    match call {
        UiCall::RegionAct { action, id } => act(screen, *action, id),
        UiCall::GameCommand(GameCommand::Quit) => {
            // The HUD asked already: the classic Quit's own steps, without its question.
            save_view(screen);
            ctx().sc4().request_quit_from_region(false);
            true
        }
        UiCall::GameCommand(GameCommand::RadioToggle) => {
            if let Some(r) = radio() {
                r.turn_on(!r.is_on());
            }
            true
        }
        UiCall::GameCommand(GameCommand::RadioNext) => {
            if let Some(r) = radio() {
                r.play_next_song(true);
            }
            true
        }
        _ => false,
    }
}

/// Enters the picked tile's city (or founds one there) as the classic card's button does.
pub(super) fn enter_picked(screen: &Rc<WinRegionScreen>) {
    let Some(view) = screen.region_view.borrow().clone() else { return };
    if screen.signpost_active() && view.get_selected_city().is_some() {
        WinInterface::on_command(&**screen, REGION_COMMAND, PLAY_SELECTED);
        hide_signposts(screen);
    }
}

/// [`enter_picked`], unless the save-compatibility question has to come first. A folder theme may not show that
/// question, so it is never held.
pub(super) fn enter_unless_held(screen: &Rc<WinRegionScreen>, builtin_theme: bool) {
    if !(builtin_theme && super::compat::hold_entry()) {
        enter_picked(screen);
    }
}

/// Whether a left press at the point (the screen's coordinates) is the second click of the map's double click on the
/// picked tile, which the classic screen answers by entering the city.
pub(super) fn press_would_enter(screen: &WinRegionScreen, x: i32, y: i32) -> bool {
    if !screen.signpost_active() {
        return false;
    }
    let Some(view) = screen.region_view.borrow().clone() else { return false };
    let double_click = av_win::services::wcm().map_or(0, |w| w.get_double_click_time_milliseconds());
    screen.timers[1].borrow().get_elapsed_time() < double_click
        && view
            .get_city_at_point(x, y)
            .zip(view.get_selected_city())
            .is_some_and(|(hit, picked)| Rc::ptr_eq(&hit, &picked))
}

fn act(screen: &Rc<WinRegionScreen>, action: RegionAction, id: &str) -> bool {
    if is_for_a_mod(action) {
        act_for_mods(action, id);
        return true;
    }
    let Some(view) = screen.region_view.borrow().clone() else { return true };
    let builtin = open_theme_is_builtin();
    if is_destructive(action) && super::compat::refuse_while_copying() {
        return true;
    }
    if changes_the_region(action) && region_busy() {
        crate::log_line!("avenue: html ui: region.act({action:?}) waits: the region is being converted or restored");
        return true;
    }
    if !action_allowed(action, builtin) {
        crate::log_line!(
            "avenue: html ui: region.act({action:?}) refused: a third-party theme cannot destroy player data"
        );
        return true;
    }
    match action {
        RegionAction::Pick => pick(screen, &view, id),
        RegionAction::Unpick => screen.restore_signposts(),
        RegionAction::Play | RegionAction::Found | RegionAction::Abandon => {
            if !id.is_empty() && !is_picked(screen, &view, id) {
                pick(screen, &view, id);
            }
            if screen.signpost_active() && view.get_selected_city().is_some() {
                if action == RegionAction::Abandon {
                    WinInterface::on_command(&**screen, REGION_COMMAND, ABANDON_SELECTED);
                } else {
                    enter_unless_held(screen, builtin != Some(false));
                }
            }
        }
        RegionAction::ToggleNames => {
            press(screen, NAMES_BUTTON, screen.labels_mode() != 1);
            WinInterface::on_command(&**screen, REGION_COMMAND, TOGGLE_NAMES);
        }
        RegionAction::ToggleBorders => {
            press(screen, BORDERS_BUTTON, !view.grid());
            WinInterface::on_command(&**screen, DISPLAY_COMMAND, TOGGLE_BORDERS);
        }
        // The options are the HUD's own panel (the `settings` state and `settings.set`): the classic preferences
        // dialog is not shown while the HUD is up, so there is nothing to open in the game.
        RegionAction::Options => {}
        RegionAction::New => {
            WinInterface::on_command(&**screen, REGION_COMMAND, NEW_REGION);
        }
        RegionAction::Save => {
            save_view(screen);
            CACHE.with_borrow_mut(|cache| cache.saved = Some(Instant::now()));
        }
        RegionAction::Open => open(screen, id),
        RegionAction::Delete => {
            delete(screen);
        }
        // The game has no way to rename a region or a city from the region view.
        RegionAction::Rename | RegionAction::RenameCity => return false,
        // The large-city conversion is not part of the vanilla game: its actions do nothing.
        RegionAction::MegaCity | RegionAction::MegaCityCancel | RegionAction::MegaCityConfirm => {}
        RegionAction::RestoreBackup => RESTORE.with_borrow_mut(Restore::ask),
        RegionAction::RestoreBackupCancel => RESTORE.with_borrow_mut(Restore::cancel),
        RegionAction::RestoreBackupConfirm => RESTORE.with_borrow_mut(|restore| restore.confirm(id)),
        RegionAction::ModButton | RegionAction::ModConfirmYes | RegionAction::ModConfirmNo => {}
    }
    hide_signposts(screen);
    true
}

/// The actions on what a mod placed on the region view: its buttons and the answers to its question.
fn is_for_a_mod(action: RegionAction) -> bool {
    matches!(action, RegionAction::ModButton | RegionAction::ModConfirmYes | RegionAction::ModConfirmNo)
}

/// Hands a mod action to the one mod that owns its target, `id` being `<owner>/<button or question id>`: a press
/// goes to the button's mod as `RegionButtonPressed`, an answer to the question's mod as `ConfirmAnswered` (the
/// question is gone from then on). The mod's own work (a job) changes the region, never this call. False, logged with
/// the reason, when the owner has no such enabled button or waiting question, is off, or the id names no owner.
fn act_for_mods(action: RegionAction, id: &str) -> bool {
    let Some((owner, target)) = id.split_once('/') else {
        crate::log_line!("avenue: html ui: region.act({action:?}) refused: {id:?} names no mod (`<owner>/<id>`)");
        return false;
    };
    let (reached, what) = match action {
        RegionAction::ModButton => (av_mods::site::region_button_pressed(owner, target), "button"),
        RegionAction::ModConfirmYes | RegionAction::ModConfirmNo => {
            (av_mods::site::confirm_answered(owner, target, action == RegionAction::ModConfirmYes), "question")
        }
        _ => return false,
    };
    if !reached {
        crate::log_line!("avenue: html ui: region.act({action:?}) refused: {owner} has no {what} {target}");
    }
    reached
}

/// Picks a city's tile as a click on it does: it becomes the map's selection, then the classic click on a selected
/// tile runs (its sound, the signpost, the picked state).
fn pick(screen: &Rc<WinRegionScreen>, view: &WinRegionView, id: &str) {
    let Some(tile) = tile_of(view, id) else { return };
    screen.put_signpost_active(false);
    let old = view.selected_city.replace(Some(tile.clone()));
    if !old.as_ref().is_some_and(|o| Rc::ptr_eq(o, &tile)) {
        view.invalidate_region(&tile);
        if let Some(old) = old {
            view.invalidate_region(&old);
        }
    }
    WinInterface::on_mouse_down_l(&**screen, 0, 0, 0);
}

fn is_picked(screen: &WinRegionScreen, view: &WinRegionView, id: &str) -> bool {
    screen.signpost_active()
        && view.get_selected_city().is_some_and(|tile| {
            let (x, y) = tile_position(&tile);
            city_id(x, y) == id
        })
}

fn tile_of(view: &WinRegionView, id: &str) -> Option<Rc<RegionViewCity>> {
    let position = parse_city_id(id)?;
    view.cities.borrow().iter().find(|tile| tile_position(tile) == position).cloned()
}

/// Sets a classic toggle button the way a click leaves it, for the command that reads it.
fn press(screen: &WinRegionScreen, id: u32, on: bool) {
    if let Some(button) = screen.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN)
        && let Some(button) = btn::as_btn(&*button)
    {
        WinBtnInterface::set_checked(button, on);
    }
}

/// Keeps the open region and where the view stands in the preferences, as the classic Quit does before it quits:
/// the next start opens here.
fn save_view(screen: &WinRegionScreen) {
    screen.set_user_preferences_to_current_region();
    screen.set_user_preferences_to_current_position();
}

/// Opens another region, as the classic region list does.
fn open(screen: &WinRegionScreen, id: &str) {
    let app = ctx().sc4();
    let Some(nation) = app.get_nation() else { return };
    let index = (0..nation.get_region_count()).find_map(|index| {
        let index = u32::try_from(index).ok()?;
        (nation.get_region(index)?.get_directory_name().as_str() == id).then_some(index)
    });
    let Some(index) = index else { return };
    if i64::from(index) == i64::from(nation.get_active_region_index()) {
        return;
    }
    nation.set_active_region(index);
    screen.set_user_preferences_to_current_region();
    app.request_go_to_region_view(false);
}

/// Whether the theme that is up may run the calls that destroy player data. The built-in themes ask the player
/// themselves before they call; a theme loaded from a folder (the environment's or a mod's) is untrusted markup that
/// could hide the call behind an invisible element or answer the question for the player, so its deletes are
/// refused (the player can switch to a built-in theme to delete a region). Trust follows where the theme was loaded
/// from, never the id its own manifest declares. `builtin` is `None` with no theme up: there is no HUD to refuse.
pub(super) fn destructive_calls_allowed(builtin: Option<bool>) -> bool {
    builtin.unwrap_or(true)
}

/// Whether the theme may run the region action: the ones that destroy or replace a region or a city (delete,
/// abandon, restoring a backup) are refused to a folder theme.
fn action_allowed(action: RegionAction, builtin: Option<bool>) -> bool {
    !is_destructive(action) || destructive_calls_allowed(builtin)
}

/// The actions that destroy or replace player data.
fn is_destructive(action: RegionAction) -> bool {
    matches!(action, RegionAction::Delete | RegionAction::Abandon | RegionAction::RestoreBackupConfirm)
}

/// The actions that change which region is open or what is in it: they wait while a restore runs.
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
            | RegionAction::RestoreBackupConfirm
    )
}

/// Whether the open HUD shows the theme built into the game, if there is a HUD.
fn open_theme_is_builtin() -> Option<bool> {
    let hud = super::HUD.with(|h| h.try_borrow().ok().and_then(|h| h.clone()))?;
    Some(hud.is_builtin_theme)
}

/// Deletes the open region once the HUD has asked, as the classic Delete does after its own question. The classic
/// button is off when the region is the only one.
fn delete(screen: &WinRegionScreen) {
    let app = ctx().sc4();
    let Some(nation) = app.get_nation() else { return };
    if nation.get_region_count() <= 1 {
        return;
    }
    nation.delete_region(screen.region_index().cast_unsigned());
    screen.set_user_preferences_to_current_region();
    app.request_go_to_region_view(false);
}

// ---- The classic region panel ----------------------------------------------------------------------------------

/// The ids of the buttons added to the classic region panel; each is also the parameter of the command it sends.
const CLASSIC_RESTORE: u32 = 0x4a76_0002;
/// Not a button: the command the panel posts itself to tell the player something from the message loop.
const CLASSIC_NOTICE: u32 = 0x4a76_0003;

/// The classic panel's buttons: restoring while the region has a backup.
fn classic_buttons(has_backups: bool) -> Vec<RegionPanelButton> {
    vec![RegionPanelButton {
        id: CLASSIC_RESTORE,
        caption: "Restore Backup".to_owned(),
        tip: "Restore Backup|Put the region back as one of its backups holds it. The region as it is now is kept \
                  as a new backup first."
            .to_owned(),
        width: 144,
        shown: has_backups,
    }]
}

/// What Avenue adds to the classic region screen: the classic panel's buttons.
struct ClassicExtras;

impl RegionPanelExtras for ClassicExtras {
    fn buttons(&self) -> Vec<RegionPanelButton> {
        let dir = active_region_dir();
        look_at_disk(dir.as_deref());
        let has_backups = RESTORE.with_borrow(|restore| !restore.listed.is_empty());
        classic_buttons(has_backups)
    }

    fn press(&self, screen: &Rc<WinRegionScreen>, id: u32) -> bool {
        match id {
            CLASSIC_RESTORE => classic_restore(screen),
            CLASSIC_NOTICE => {
                if let Some((title, text)) = NOTICE.take() {
                    av_ui::region_dialogs::generic_notification_dialog_text(
                        &EngineString::from(title.as_str()),
                        &EngineString::from(text.as_str()),
                    );
                }
            }
            _ => return false,
        }
        true
    }

    /// Lets a restore finish. Without the HUD up, a failure is told in the game's own dialog, from
    /// the message loop rather than the paint ([`CLASSIC_NOTICE`]).
    fn tick(&self, screen: &Rc<WinRegionScreen>) {
        let running = RESTORE.with_borrow(|restore| restore.job.is_some());
        if !running || !poll_jobs_and_tell(running) || open_theme_is_builtin().is_some() {
            return;
        }
        if let (Some(wm), Some(me)) = (av_win::services::wm(), screen.base.this()) {
            let (code, notice) = (u64::from(REGION_COMMAND), u64::from(CLASSIC_NOTICE));
            wm.post_message_to_target5(Some(&me), av_win::message::msg::COMMAND, code, notice, 0);
        }
    }

    /// A restore holds the region until it ends: the classic buttons that would enter, delete or
    /// switch it wait.
    fn holds_the_region(&self) -> bool {
        region_busy()
    }
}

/// [`poll_jobs`] after the restore was seen `running`; true when it failed now
/// and, with no HUD up, its reason waits in [`NOTICE`] (the dialog it failed in is the HUD's, so it is closed).
fn poll_jobs_and_tell(running: bool) -> bool {
    poll_jobs();
    if open_theme_is_builtin().is_some() {
        return false;
    }
    let failed = |busy: bool, job: bool, error: &str| (busy && !job && !error.is_empty()).then(|| error.to_owned());
    let restore = RESTORE.with_borrow_mut(|restore| {
        let why = failed(running, restore.job.is_some(), &restore.error);
        if why.is_some() {
            restore.cancel();
        }
        why
    });
    let notice = restore.map(|why| ("Restore Backup".to_owned(), capitalized(&why)));
    let told = notice.is_some();
    if told {
        NOTICE.set(notice);
    }
    told
}

fn capitalized(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The open region's name, for the questions.
fn active_region_name() -> String {
    ctx()
        .try_sc4()
        .and_then(|app| app.get_nation())
        .and_then(|nation| nation.get_active_region())
        .map(|region| region.get_name().as_str().to_owned())
        .unwrap_or_default()
}

/// The classic Restore button: lists the region's backups in the game's list dialog, asks once more, then starts the
/// same restore as the HUD's dialog.
fn classic_restore(screen: &Rc<WinRegionScreen>) {
    if region_busy() {
        return;
    }
    let listed = RESTORE.with_borrow_mut(|restore| {
        restore.relist(active_region_dir().as_deref());
        restore.listed.clone()
    });
    if listed.is_empty() {
        return;
    }
    let lines: Vec<String> = listed.iter().map(RegionBackup::line).collect();
    let parent = screen.base.this();
    let Some(picked) =
        av_ui::win_region_screen::display_restore_backup_dialog(parent.as_ref(), &lines, "Restore Backup", "Restore")
    else {
        return;
    };
    let backup = &listed[picked];
    let title = format!("Restore {}?", active_region_name());
    let text = format!(
        "The region goes back to its backup of {}. The region as it is now is kept as a new backup first.",
        backup.made
    );
    let yes = EngineString::from("Restore");
    let no = EngineString::from("Cancel");
    if av_ui::region_dialogs::generic_confirmation_dialog(
        &EngineString::from(title.as_str()),
        &EngineString::from(text.as_str()),
        Some(&yes),
        Some(&no),
    ) {
        RESTORE.with_borrow_mut(|restore| restore.confirm(&backup.id));
    }
}

/// Gives the classic region screen its Avenue buttons (see [`ClassicExtras`]). Run once at boot.
pub(super) fn install_classic_extras() {
    av_ui::win_region_screen::set_region_panel_extras(Some(Rc::new(ClassicExtras)));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The running mods' region UI reaches the HUD: every button with its owner, only the oldest question, every
    /// task's progress; with nothing from the mods the slots empty again.
    #[test]
    fn the_mods_region_ui_fills_the_region_slots() {
        use av_mods::{ConfirmSpec, ModId, Owned, RegionButtonSpec, RegionProgress};
        let owner = ModId::new("a_mod").unwrap();
        let owned = |spec| Owned { owner: owner.clone(), spec };
        let buttons = [
            owned(RegionButtonSpec { id: "go".into(), label: "Go".into(), enabled: true }),
            owned(RegionButtonSpec { id: "stop".into(), label: "Stop".into(), enabled: false }),
        ];
        let confirms = [
            Owned { owner: owner.clone(), spec: ConfirmSpec { id: "first".into(), text: "Sure?".into() } },
            Owned { owner: owner.clone(), spec: ConfirmSpec { id: "second".into(), text: "Really?".into() } },
        ];
        let progress = [Owned { owner: owner.clone(), spec: RegionProgress { id: "job".into(), done: 3, total: 9 } }];
        let mut region = RegionState::default();
        fill_mod_slots(&buttons, &confirms, &progress, &mut region);
        let labels: Vec<(&str, &str, bool)> =
            region.region_mod_buttons.iter().map(|b| (b.id.as_str(), b.owner.as_str(), b.enabled)).collect();
        assert_eq!(labels, [("go", "a_mod", true), ("stop", "a_mod", false)]);
        assert_eq!(region.region_mod_buttons[1].label, "Stop");
        let confirm = region.mod_confirm.clone().expect("a question");
        assert_eq!((confirm.id.as_str(), confirm.owner.as_str(), confirm.text.as_str()), ("first", "a_mod", "Sure?"));
        let task = &region.mod_progress[0];
        assert_eq!((task.id.as_str(), task.owner.as_str(), task.done, task.total), ("job", "a_mod", 3, 9));
        fill_mod_slots(&[], &[], &[], &mut region);
        assert!(region.region_mod_buttons.is_empty() && region.mod_confirm.is_none() && region.mod_progress.is_empty());
    }

    /// Behaviour: a press of a mod's region button reaches its owner once, as `RegionButtonPressed` with the
    /// button's own id; the same button id under another owner, an unknown owner and an id with no owner reach
    /// nobody. Why: a region button belongs to one mod (contract: owner-scoped UI), and its press must not be heard
    /// by the others.
    #[test]
    fn a_mod_button_press_reaches_its_owner_once() {
        use crate::mod_cli::test_mod;
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().expect("a temp folder");
        test_mod::install(dir.path());
        av_mods::site::region_opened();
        // `b` registered the same button; switched off, its button reaches nobody.
        av_mods::site::with_mods(|mods| mods.disable_live("b").expect("b is switched off"));
        let pressed = act_for_mods(RegionAction::ModButton, "a/go");
        let refused = [
            act_for_mods(RegionAction::ModButton, "b/go"),
            act_for_mods(RegionAction::ModButton, "deaf/go"),
            act_for_mods(RegionAction::ModButton, "a/stop"),
            act_for_mods(RegionAction::ModButton, "nobody/go"),
            act_for_mods(RegionAction::ModButton, "go"),
        ];
        let (a, deaf) = (test_mod::lines("a"), test_mod::lines("deaf"));
        av_mods::site::uninstall();
        assert!(pressed, "{a:?}");
        assert_eq!(refused, [false; 5]);
        assert_eq!(a, ["region opened", "pressed go"]);
        assert!(deaf.is_empty(), "{deaf:?}");
    }

    /// Behaviour: the player's answer reaches the mod that asked, with yes or no, and the question leaves the HUD's
    /// slot; answering it again reaches nobody. Why: a question is answered once (a second yes must not start a
    /// second conversion).
    #[test]
    fn a_confirm_answer_clears_the_question() {
        use crate::mod_cli::test_mod;
        let _turn = crate::mod_boot::decide_turn();
        let dir = tempfile::tempdir().expect("a temp folder");
        test_mod::install(dir.path());
        av_mods::site::region_opened();
        assert!(act_for_mods(RegionAction::ModButton, "a/go"));
        let slot = || {
            let mut region = RegionState::default();
            av_mods::site::with_mods(|mods| {
                let ui = mods.ui_state();
                fill_mod_slots(ui.region_buttons(), ui.pending_confirms(), ui.region_progress(), &mut region);
            });
            region.mod_confirm.map(|q| format!("{}/{}", q.owner, q.id))
        };
        let asked = slot();
        let wrong_owner = act_for_mods(RegionAction::ModConfirmYes, "b/sure");
        let answered = act_for_mods(RegionAction::ModConfirmYes, "a/sure");
        let after = slot();
        let again = act_for_mods(RegionAction::ModConfirmNo, "a/sure");
        let a = test_mod::lines("a");
        av_mods::site::uninstall();
        assert_eq!(asked.as_deref(), Some("a/sure"));
        assert!(!wrong_owner && answered && !again);
        assert_eq!(after, None, "the answered question leaves the slot");
        assert_eq!(a, ["region opened", "pressed go", "answered sure true"]);
    }

    /// A theme loaded from a folder cannot delete a region, whatever id it declares; the built-in theme and a missing
    /// HUD can.
    #[test]
    fn only_the_builtin_theme_may_delete_regions() {
        assert!(destructive_calls_allowed(None));
        assert!(destructive_calls_allowed(Some(true)));
        assert!(!destructive_calls_allowed(Some(false)));
    }

    /// Abandoning a city destroys it, so it is gated like Delete: a folder theme is refused both, the built-in theme
    /// is allowed, and the harmless actions never depend on the theme.
    #[test]
    fn folder_themes_cannot_abandon_cities_or_delete_regions() {
        for action in [RegionAction::Abandon, RegionAction::Delete, RegionAction::RestoreBackupConfirm] {
            assert!(!action_allowed(action, Some(false)));
            assert!(action_allowed(action, Some(true)));
            assert!(action_allowed(action, None));
        }
        assert!(action_allowed(RegionAction::Play, Some(false)));
        assert!(action_allowed(RegionAction::RestoreBackup, Some(false)), "opening the dialog changes nothing");
    }

    /// Behaviour (Avenue-only): the classic region panel offers "Restore Backup" while the region has a backup, with
    /// the retail region buttons' two-part tooltip. Why: the same way in as the HUD's, in the game's own panel, and
    /// only when it applies.
    #[test]
    fn the_classic_panel_offers_what_applies_to_the_region() {
        let shown = |backups| -> Vec<(u32, String)> {
            classic_buttons(backups).into_iter().filter(|b| b.shown).map(|b| (b.id, b.caption)).collect()
        };
        let restore = (CLASSIC_RESTORE, "Restore Backup".to_owned());
        assert_eq!(shown(false), []);
        assert_eq!(shown(true), [restore]);
    }

    fn backup(id: &str, made: &str, tiles: usize) -> RegionBackup {
        RegionBackup { id: id.to_owned(), made: made.to_owned(), tiles }
    }

    /// Behaviour (Avenue-only): the HUD's restore button shows only while the region has a backup; the dialog lists
    /// the backups newest first with when each was made and its tiles, opens only when asked and closes on cancel.
    /// Why: there is nothing to restore without a backup, and nothing is restored without the player's answer.
    #[test]
    fn the_restore_button_shows_only_with_a_backup() {
        let mut region = RegionState::default();
        let mut restore = Restore::default();
        restore.fill(&mut region);
        assert!(!region.has_backups && !region.restore_open && region.backups.is_empty());
        restore.ask();
        restore.fill(&mut region);
        assert!(!region.restore_open, "nothing to list");
        restore.listed = vec![
            backup("Timbuktu-20261205-080000", "2026-12-05 08:00:00", 16),
            backup("Timbuktu-20261201-101500", "2026-12-01 10:15:00", 1),
        ];
        restore.fill(&mut region);
        assert!(region.has_backups && region.restore_open && !region.restore_working);
        let entry = |id: &str, made: &str, tiles: &str| RegionBackupEntry {
            id: id.to_owned(),
            made: made.to_owned(),
            tiles: tiles.to_owned(),
        };
        assert_eq!(
            region.backups,
            [
                entry("Timbuktu-20261205-080000", "2026-12-05 08:00:00", "16 tiles"),
                entry("Timbuktu-20261201-101500", "2026-12-01 10:15:00", "1 tile"),
            ]
        );
        restore.cancel();
        restore.fill(&mut region);
        assert!(!region.restore_open && region.has_backups);
    }

    /// Behaviour (Avenue-only): a restore that failed keeps the dialog open with the reason, and one that finished
    /// puts the backup in place of the region, closes the dialog and has the region read again. Why: the player sees
    /// the outcome where they asked, and the HUD and the classic panel share this one way to restore.
    #[test]
    fn the_restore_answer_puts_the_backup_in_place_or_says_why() {
        let (sender, done) = channel();
        let region_dir = PathBuf::from("/nowhere/Timbuktu");
        let mut restore = Restore { open: true, job: Some(RestoreJob { region_dir, done }), ..Restore::default() };
        assert!(!restore.poll(), "still running");
        let mut region = RegionState::default();
        restore.listed = vec![backup("Timbuktu-20261205-080000", "2026-12-05 08:00:00", 16)];
        restore.fill(&mut region);
        assert!(region.restore_working && region.restore_open);
        sender.send(Err(io::Error::new(io::ErrorKind::InvalidInput, "not a backup of this region"))).unwrap();
        assert!(!restore.poll());
        assert!(restore.open && restore.job.is_none());
        assert_eq!(restore.error, "the backup could not be restored: not a backup of this region");

        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("Regions").join("Timbuktu");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("City - North.sc4"), b"as backed up").unwrap();
        let root = base.path().join("RegionBackups");
        crate::region_backup::backup_region_dir(&dir, &root, "20261205-080000").unwrap();
        std::fs::write(dir.join("City - North.sc4"), b"played since").unwrap();
        let staged = super::super::compat::stage_restore_in(&root, &dir, "Timbuktu-20261205-080000", "20261210-120000");
        let (sender, done) = channel();
        restore.job = Some(RestoreJob { region_dir: dir.clone(), done });
        sender.send(staged).unwrap();
        assert!(restore.poll(), "the region is read again");
        assert!(!restore.open && restore.job.is_none() && restore.error.is_empty());
        assert_eq!(std::fs::read(dir.join("City - North.sc4")).unwrap(), b"as backed up");
    }

    /// Behaviour (Avenue-only): the console theme's region strip has the "Restore Backup" key only while the region
    /// has a backup, and its dialog lists each backup with a Restore button naming it. Why: the HUD offers what the
    /// classic panel offers, only when it applies.
    #[test]
    fn the_console_strip_offers_a_restore_only_with_a_backup() {
        let themes = avenue_ui::ThemeSet::builtin("console");
        let render = |snap: &UiStateSnapshot| {
            let (tree, errors) = avenue_ui::Renderer::default().render(&themes, &snap.to_value());
            assert_eq!(errors, Vec::new());
            tree.to_html()
        };
        let mut snap = UiStateSnapshot::default();
        "region".clone_into(&mut snap.scene);
        assert!(!render(&snap).contains("data-key=\"restore-backup\""), "no backup, no key");
        snap.region.has_backups = true;
        snap.region.backups = vec![RegionBackupEntry {
            id: "Timbuktu-20261205-080000".to_owned(),
            made: "2026-12-05 08:00:00".to_owned(),
            tiles: "16 tiles".to_owned(),
        }];
        let html = render(&snap);
        assert!(html.contains("data-key=\"restore-backup\""), "{html}");
        assert!(!html.contains("2026-12-05 08:00:00"), "the dialog waits to be asked");
        snap.region.restore_open = true;
        let html = render(&snap);
        assert!(html.contains("2026-12-05 08:00:00") && html.contains("16 tiles"), "{html}");
        assert!(html.contains("Timbuktu-20261205-080000"), "the Restore button names the backup");
    }

    /// A region folder `Regions/Timbuktu` holding one city, and the backups folder beside `Regions`.
    fn temp_region(city: &[u8]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("Regions").join("Timbuktu");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("City - A.sc4"), city).unwrap();
        let root = base.path().join("RegionBackups");
        (base, dir, root)
    }

    /// Behaviour (Avenue-only): a restore that ends after the region changed (a city played and saved while the
    /// backup was copied) restores nothing: the region keeps the new save and the dialog says why. Why: the restore
    /// keeps the region as it was when it started and deletes the folder it replaces; a save made later is in
    /// neither.
    #[test]
    fn a_restore_never_replaces_a_region_changed_since_it_started() {
        let (_base, dir, root) = temp_region(b"as backed up");
        crate::region_backup::backup_region_dir(&dir, &root, "20261205-080000").unwrap();
        std::fs::write(dir.join("City - A.sc4"), b"played before the restore").unwrap();
        let staged =
            super::super::compat::stage_restore_in(&root, &dir, "Timbuktu-20261205-080000", "20261210-120000").unwrap();
        std::fs::write(dir.join("City - A.sc4"), b"played while it copied").unwrap();
        let (sender, done) = channel();
        let mut restore =
            Restore { open: true, job: Some(RestoreJob { region_dir: dir.clone(), done }), ..Restore::default() };
        sender.send(Ok(staged)).unwrap();
        assert!(!restore.poll(), "the region on disk is as the player left it");
        assert_eq!(std::fs::read(dir.join("City - A.sc4")).unwrap(), b"played while it copied");
        assert!(!dir.parent().unwrap().join(".Timbuktu.restore").exists(), "the copy is not left beside the region");
        assert!(restore.open && restore.job.is_none() && restore.error.contains("changed"), "{}", restore.error);
    }

    /// Behaviour (Avenue-only): the classic region screen is told the region is held while a restore
    /// runs, so its retail buttons and the map's double click wait. Why: they would enter, delete or switch the region
    /// the job replaces when it ends.
    #[test]
    fn the_classic_screen_is_told_while_a_job_holds_the_region() {
        assert!(!ClassicExtras.holds_the_region());
        let (_sender, done) = channel();
        RESTORE.with_borrow_mut(|r| r.job = Some(RestoreJob { region_dir: PathBuf::from("/nowhere/Timbuktu"), done }));
        assert!(ClassicExtras.holds_the_region());
        RESTORE.with_borrow_mut(|r| r.job = None);
    }

    /// The disk as [`DiskLook`] sees it, counting what it is asked.
    #[derive(Default)]
    struct FakeDisk {
        stamps: std::cell::Cell<DiskStamps>,
        stats: std::cell::Cell<u32>,
        listings: std::cell::Cell<u32>,
    }

    impl Disk for FakeDisk {
        fn stamps(&self, _dir: &Path) -> DiskStamps {
            self.stats.set(self.stats.get() + 1);
            self.stamps.get()
        }
        fn backups(&self, _dir: &Path) -> Vec<RegionBackup> {
            self.listings.set(self.listings.get() + 1);
            vec![backup("Timbuktu-20261205-080000", "2026-12-05 08:00:00", 16)]
        }
    }

    /// Behaviour (Avenue-only, live play): the backups folder is listed again only when it or the region's folder
    /// changed (their times are looked at once a second at most), when another region opens, or after a job ended;
    /// 300 paints at 240 frames a second list it once. A deterministic run lists it each time, as before. Why: a
    /// listing reads every backup folder, and the HUD and the classic panel asked for one twice a second each from
    /// the paint.
    #[test]
    fn the_backups_are_listed_again_only_when_the_disk_changed() {
        let _live = framework::clock::deterministic_on_this_thread(false);
        let disk = FakeDisk::default();
        let mut look = DiskLook::default();
        let dir = Path::new("/nowhere/Timbuktu");
        let start = Instant::now();
        let frame = Duration::from_micros(4_167);
        let mut now = start;
        for _ in 0..300 {
            look.look(Some(dir), now, &disk);
            now += frame;
        }
        assert_eq!(disk.listings.get(), 1, "nothing changed in 1.25 s");
        assert!(disk.stats.get() <= 2, "the folders' times are looked at once a second: {}", disk.stats.get());
        assert_eq!(look.backups.len(), 1);

        disk.stamps.set((Some(UNIX_EPOCH + Duration::from_secs(5)), None));
        now += Duration::from_secs(1);
        look.look(Some(dir), now, &disk);
        assert_eq!(disk.listings.get(), 2, "a new backup is seen within a second");
        let mega = Path::new("/nowhere/Mega");
        look.look(Some(mega), now, &disk);
        assert_eq!(disk.listings.get(), 3, "another region is listed at once");
        look.forget();
        look.look(Some(mega), now, &disk);
        assert_eq!(disk.listings.get(), 4, "a job that ended has it listed at once");
        look.look(None, now, &disk);
        assert!(look.backups.is_empty(), "no region, nothing listed");

        let _deterministic = framework::clock::deterministic_on_this_thread(true);
        let listed = disk.listings.get();
        look.look(Some(dir), now, &disk);
        look.look(Some(dir), now, &disk);
        assert_eq!(disk.listings.get(), listed + 2, "a deterministic run reads the disk every time");
    }

    /// A city's id is its tile's position, and reads back to it.
    #[test]
    fn city_ids_are_tile_positions() {
        assert_eq!(city_id(3, -2), "3,-2");
        assert_eq!(parse_city_id("3,-2"), Some((3, -2)));
        assert_eq!(parse_city_id(""), None);
        assert_eq!(parse_city_id("big-city"), None);
    }

    /// The strip counts founded cities over every tile of the region, singular and plural.
    #[test]
    fn tile_counts_read_as_sentences() {
        assert_eq!(tiles_label(9, 17), "9 cities on 17 tiles");
        assert_eq!(tiles_label(1, 1), "1 city on 1 tile");
        assert_eq!(tiles_label(0, 4), "0 cities on 4 tiles");
        assert_eq!(cities_label(1), "1 city");
    }

    /// Small, medium and large tiles are 1, 2 and 4 kilometres a side.
    #[test]
    fn tile_sizes_follow_the_size_shift() {
        assert_eq!(tile_label(0), "Small tile, 1×1 km");
        assert_eq!(tile_label(1), "Medium tile, 2×2 km");
        assert_eq!(tile_label(2), "Large tile, 4×4 km");
    }

    /// The mix always adds up to 100 and is empty for a city with nobody in it.
    #[test]
    fn the_mix_adds_up_to_a_hundred() {
        assert_eq!(mix(7000, 2000, 1000), [70, 20, 10]);
        assert_eq!(mix(1, 1, 1), [34, 33, 33]);
        assert_eq!(mix(0, 0, 0), Vec::<i32>::new());
        assert_eq!(mix(5, 0, 0), [100, 0, 0]);
        assert_eq!(mix(2, 1, 0).iter().sum::<i32>(), 100);
    }

    /// The last-played month is the save file's month.
    #[test]
    fn months_read_from_seconds_since_1970() {
        assert_eq!(month_label(0), "Jan 1970");
        assert_eq!(month_label(1_441_065_600), "Sep 2015");
        assert_eq!(month_label(951_782_400), "Feb 2000");
        assert_eq!(month_label(1_798_675_200), "Dec 2026");
    }
}
