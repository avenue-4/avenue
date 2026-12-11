//! Layer C: template cities and the helpers that clear or flatten a city.
//!
//! A template is a city a test plays once (the recipe below, through the game's own commands:
//! PlaceNetwork / PlaceZone / PlaceLot and the simulation running), saves, and keeps; other tests
//! load it instead of replaying minutes of growth. Where they live: the repository keeps no city
//! files (the Lua scenarios stage the game's own GameData cities, `Game::stage_city`, and the
//! recordings of the original keep text), so a template is generated data under
//! `<target>/av-e2e/templates/<name>/`: the `.sc4` the game wrote and `key.txt`, the hash of this
//! file, of `state/setup.rs` (the recipe and the commands it uses) and of the test binary's size and
//! modification time, so a rebuilt game grows its templates again and a growth regression cannot hide
//! behind a city an older build grew. A missing or stale template is grown on first use, by
//! whichever test needs it first, under a file lock, in a process of its own
//! (`child::grow_template`); that test then loads the stored file like every later one, so every
//! test that loads a template starts from the same city, whoever grew it (the `templates` test
//! grows all three on purpose). `SC4E2E_REBUILD_TEMPLATES=1` grows it again on every load.
//!
//! The templates are new tiles of the Timbuktu region (LaunchCity of an unfounded tile, the same
//! tile every time), named `Tpl...`; loading one stages its file into the test's own user dir and
//! opens it with the game's LaunchCity, like `load_city_from_data`.

use std::path::PathBuf;

use crate::game::Game;
use crate::ids::Net;
use crate::read::Area;
use crate::state::Zone;

/// The region every template lives in.
pub const REGION: &str = "Timbuktu";

/// Lot configuration ids of the recipes (scenarios/lua/catalog.lua, the game's own exemplars).
pub mod lots {
    /// Up4x4_CoalPowerPlant.
    pub const COAL_POWER: u32 = 0x0200_0002;
    /// Uw1x1_Water Tower.
    pub const WATER_TOWER: u32 = 0x0300_0001;
    /// Uw1x1_WaterPumpingStation.
    pub const WATER_PUMP: u32 = 0x0300_0002;
}

/// The template cities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    /// A new tile, founded, the whole terrain flattened a little above sea level. Nothing built.
    FlatEmpty,
    /// The flat tile with the growth layout of scenarios/diff/growth.lua (a coal plant, one road,
    /// residential on one side and industry on the other), a water tower with pipes under the
    /// zones, then 12 months at the fastest speed.
    Basic,
    /// A bigger town for traffic: a grid of roads over R, C and I zones fed by two coal plants
    /// and water, then 24 months.
    Traffic,
}

impl Template {
    pub const ALL: [Template; 3] = [Template::FlatEmpty, Template::Basic, Template::Traffic];

    /// The city name, which is also the file's stem.
    pub fn city_name(self) -> &'static str {
        match self {
            Template::FlatEmpty => "TplFlat",
            Template::Basic => "TplBasic",
            Template::Traffic => "TplTraffic",
        }
    }

    /// The template whose city is named `name`.
    pub fn from_city_name(name: &str) -> Option<Template> {
        Template::ALL.into_iter().find(|t| t.city_name() == name)
    }

    fn dir(self) -> PathBuf {
        crate::child::out_dir("templates").join(self.city_name())
    }

    /// The recipe's key: FNV-1a 64 of this file, state/setup.rs and the test binary's size and
    /// modification time (the binary holds the game code that grows the template).
    fn key() -> String {
        let binary = std::env::current_exe()
            .and_then(std::fs::metadata)
            .map(|m| {
                let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                format!("{} {}", m.len(), mtime.map_or(0, |d| d.as_nanos()))
            })
            .unwrap_or_default();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let text = include_str!("templates.rs").bytes().chain(include_str!("state/setup.rs").bytes());
        for b in text.chain(binary.bytes()) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{h:016x}")
    }

    /// The stored `.sc4`, when it exists and its key is current, unless `SC4E2E_REBUILD_TEMPLATES=1`
    /// asks for a new one.
    fn stored(self) -> Option<PathBuf> {
        if std::env::var_os("SC4E2E_REBUILD_TEMPLATES").is_some_and(|v| v == "1") {
            return None;
        }
        self.current()
    }

    /// The stored `.sc4`, when it exists and its key is current.
    fn current(self) -> Option<PathBuf> {
        let dir = self.dir();
        let key = std::fs::read_to_string(dir.join("key.txt")).ok()?;
        if key.trim() != Self::key() {
            return None;
        }
        let f = dir.join(format!("{}.sc4", self.city_name()));
        f.exists().then_some(f)
    }
}

/// An exclusive lock file (released when dropped / when the process dies).
struct Lock(#[allow(dead_code, reason = "held only to keep the lock file open")] std::fs::File);

fn lock(path: PathBuf) -> Result<Lock, String> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // Blocks until no other process holds the lock, on Unix and Windows alike.
    f.lock().map_err(|e| format!("lock {}: {e}", path.display()))?;
    Ok(Lock(f))
}

impl Game {
    /// Opens a template city, paused, with drawing on, after answering the edge-mismatch dialog the
    /// load raises with "keep this terrain" (so power and plumbing run). A missing or stale template is grown and
    /// stored first, in a process of its own (`child::grow_template`), and then loaded like a
    /// stored one: a test that went on playing the city its own process had just grown would start
    /// from another state than every test that loads the file (a city load runs the aura and the
    /// developers once more, and a second load in a process draws other random numbers than the
    /// first), so two runs of the same test would part whenever one of them grew the template.
    pub fn load_template(&self, t: Template) -> Result<(), String> {
        // Finding (or growing) the stored file allocates from the arena's presentation region, so
        // the game's own allocations land at the same addresses whether this test grew the
        // template or found it stored (address-hashed sets iterate by address); for the same
        // reason the grower is not noted in the trail.
        let (_l, file) = {
            let _harness = framework::clock::begin_presentation();
            let l = lock(crate::child::out_dir("templates").join(format!("{}.lock", t.city_name())))?;
            let file = match t.stored() {
                Some(file) => file,
                None => {
                    eprintln!("template {t:?}: growing it in a process of its own");
                    crate::child::grow_template(t)?;
                    t.current()
                        .ok_or_else(|| format!("template {t:?}: the growing process stored no current template"))?
                }
            };
            (l, file)
        };
        self.note(format!("load_template {t:?}"));
        if self.in_city() {
            self.k.quit_city()?;
        }
        let rel =
            std::fs::read_to_string(t.dir().join("path.txt")).map_err(|e| format!("template {t:?}: path.txt: {e}"))?;
        let to = self.k.user_dir.join(rel.trim());
        let dst = to.parent().ok_or("template path without a folder")?.to_path_buf();
        std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        std::fs::copy(&file, &to).map_err(|e| format!("{} -> {}: {e}", file.display(), to.display()))?;
        self.note(format!("template staged at {}", to.display()));
        self.to_region(REGION)?;
        // The region lists a city under the name its regional record carries (what LaunchCity matches), and the script's SetCityName only renames the city, so the record still says "New City ..." from the launch. The template's founded tile is renamed in the region before the launch.
        if self.k.launch_city(t.city_name(), 3, false).is_err() {
            let region = av_iface::ApplicationInterface::get_nation(&*self.k.app)
                .and_then(|n| n.get_active_region())
                .ok_or("no active region")?;
            let mut renamed = false;
            let mut seen = Vec::new();
            for x in 0..64 {
                for z in 0..64 {
                    let Some(rc) = region.get_city(x, z) else { continue };
                    let mut n = framework::string::EngineString::new();
                    rc.get_city_name(&mut n);
                    let n = n.as_str().to_string();
                    if rc.get_established() {
                        seen.push((x, z, n.clone()));
                    }
                    if n == t.city_name() || (rc.get_established() && n.starts_with("New City")) {
                        rc.set_city_name(&framework::string::EngineString::from_str(t.city_name()));
                        renamed = true;
                    }
                }
            }
            if !renamed {
                // A city file the port saved into the user dir's region folder must be listed
                // founded by a later process's LoadRegion (B0458). Playing the recipe again here
                // instead would start this test from another city than the stored one.
                return self.err(format!(
                    "template {t:?}: the region does not list the stored file {}; founded tiles {seen:?}",
                    to.display()
                ));
            }
            self.k.launch_city(t.city_name(), 3, false)?;
        }
        self.wait_until("the template's city view", 300, |g| g.in_city())?;
        // Popups on for the frames after the load, as in a player's game (see `enter_new_city_named`): the power and
        // plumbing simulators wait for the message that the edge reconciliation posts only with popups on. A template
        // tile is flattened, so its edges never match the neighbours' and the reconciliation first asks through the
        // modal edge-mismatch dialog (window 0x6a4d0a59). A player answers it: the scheduled closers press its
        // declining button (picked by its No/Cancel caption: 0x6a4d0a71, the button `TERR.found` in
        // scenarios/lua/terrain.lua presses to keep this city's terrain),
        // the reconciliation returns and posts the message, and the power and plumbing simulators run from then on.
        // A differential recording of a template city must answer the dialog the same way: left open, the
        // reconciliation never returns and plumbing never runs, which is a harness difference, not the game's.
        self.k.exec("SetPopupModalDialogsEnabled true");
        self.schedule(crate::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
        self.frames(60);
        self.k.exec("SetPopupModalDialogsEnabled false");
        self.pause();
        self.frames(5);
        let name = self.city().name()?;
        self.ensure(name == t.city_name(), format!("the template loaded as {name:?}"))
    }

    /// Plays the template's recipe on a new tile, saves it to the store and leaves it open. Tests
    /// open templates with [`Game::load_template`], which runs this in a process of its own.
    pub fn generate_template(&self, t: Template) -> Result<(), String> {
        self.enter_new_city_named(t.city_name())?;
        // The tile's own file name ("City - New City (N).sc4", the region's GameData file for that
        // tile): the load stages the template under it so the user dir's copy replaces the
        // GameData one (a file under another name would leave the tile to the unfounded GameData
        // city of the same tile, which the region then lists instead).
        let tile_file = self.k.city_save_path().ok_or("the new template city has no save path")?;
        let s = self.setup();
        let (w, h) = self.city().size_cells()?;
        let sea = self.city().terrain()?.sea_level;
        s.flatten(0, 0, w as i32 - 1, h as i32 - 1, sea + 30.0)?;
        match t {
            Template::FlatEmpty => {}
            Template::Basic => {
                // scenarios/diff/growth.lua's layout (plant at 9..12 x 2..5, road x=11, I 7..10, R 12..15).
                s.place_lot(lots::COAL_POWER, 8, 4, 0)?;
                s.place_network(Net::Road, 11, 6, 11, 40)?;
                s.place_zone(Zone::ResLow, 12, 6, 15, 40)?;
                s.place_zone(Zone::IndMedium, 7, 6, 10, 40)?;
                s.place_lot(lots::WATER_TOWER, 14, 3, 0)?;
                s.place_network(Net::Pipe, 14, 3, 14, 40)?;
                s.place_network(Net::Pipe, 8, 6, 8, 40)?;
                s.place_network(Net::Pipe, 8, 41, 14, 41)?;
                self.run_months(12)?;
            }
            Template::Traffic => {
                s.place_lot(lots::COAL_POWER, 8, 4, 0)?;
                s.place_lot(lots::COAL_POWER, 50, 4, 0)?;
                s.place_lot(lots::WATER_TOWER, 30, 3, 0)?;
                s.place_lot(lots::WATER_TOWER, 31, 3, 0)?;
                // Roads every 8 cells both ways over 6..54, zones in the blocks between them.
                for k in 0..7 {
                    let c = 6 + 8 * k;
                    s.place_network(Net::Road, c, 6, c, 54)?;
                    s.place_network(Net::Road, 6, c, 54, c)?;
                    s.place_network(Net::Pipe, c + 1, 6, c + 1, 54)?;
                }
                s.place_network(Net::Pipe, 30, 3, 30, 6)?;
                for bx in 0..6 {
                    for bz in 0..6 {
                        let (x1, z1) = (7 + 8 * bx, 7 + 8 * bz);
                        let zone = match (bx + bz) % 3 {
                            0 => Zone::ResLow,
                            1 => Zone::ComLow,
                            _ => Zone::IndMedium,
                        };
                        s.place_zone(zone, x1, z1, x1 + 6, z1 + 6)?;
                    }
                }
                self.run_months(24)?;
            }
        }
        self.pause();
        let saved = self.k.save_city()?;
        let dir = t.dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::copy(&saved, dir.join(format!("{}.sc4", t.city_name())))
            .map_err(|e| format!("{}: {e}", saved.display()))?;
        // Where the game saved it, relative to the user dir: the load puts it back at the same
        // place (the region lists the files of its own folder).
        let _ = saved;
        let rel = tile_file
            .strip_prefix(&self.k.user_dir)
            .map_err(|_| format!("the template was saved outside the user dir: {}", tile_file.display()))?;
        std::fs::write(dir.join("path.txt"), rel.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("key.txt"), Template::key()).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// The Basic template, open and paused.
    pub fn basic_city(&self) -> Result<(), String> {
        self.load_template(Template::Basic)
    }

    /// Demolishes everything in `area` and dezones it (`Demolish`, `PlaceZone 0`).
    pub fn clear_area(&self, area: Area) -> Result<(), String> {
        let s = self.setup();
        s.demolish(area.x1, area.z1, area.x2, area.z2)?;
        s.place_zone(Zone::None, area.x1, area.z1, area.x2, area.z2)
    }

    /// [`Game::clear_area`] over the whole city.
    pub fn bulldoze_all(&self) -> Result<(), String> {
        let (w, h) = self.city().size_cells()?;
        self.clear_area(Area::new(0, 0, w as i32 - 1, h as i32 - 1))
    }

    /// Flattens the whole city at `height` metres (`Setup::flatten`).
    pub fn flatten(&self, height: f32) -> Result<(), String> {
        let (w, h) = self.city().size_cells()?;
        self.setup().flatten(0, 0, w as i32 - 1, h as i32 - 1, height)
    }
}
