//! The booted game and everything a test reads from it or waits for.
//! `Game` wraps the `av_test::Kernel` (the production wiring on a null GPU and a virtual clock; cities are entered through the game's own commands or, with `region`, through the region screen's clicks). Input lives in `input`, reads of the city in `read`.
//! Time. A frame is one pump turn of the framework (`Kernel::frame`): events due go into the OS queue, the window manager handles them, the clock moves 33 ms. The simulator runs one step per frame in the kernel's deterministic mode, so waits are in frames, never in wall time.
//! Modal windows. A dialog opened by a click runs its own loop inside the frame that handled the click: the test cannot act until it ends. Input meant for the dialog is therefore scheduled together with the click (`Game::tap_then`, `input::Script`); a dialog nothing ends fails the test through the kernel's modal watchdog (a panic naming the modal window) and the window tree is printed.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use av_iface::prelude::ctx;
use av_test::ui::{self, Row};
use av_test::{Kernel, KernelConfig};
use avenue::city_dump::{Block, DumpOptions, dump_current_city, parse_dump};

/// A simulator date: [`crate::state::sim::SimDate`].
pub use crate::state::sim::SimDate as Date;

/// The wall-time cap of one wait (`wait_until`, `settle`, the run_* helpers): a frame budget alone
/// does not bound a wait whose frames themselves hang or crawl (pitfall 7 of the e2e plan).
/// `SC4E2E_WAIT_WALL_S`, default 600 s.
fn wait_wall_cap() -> std::time::Duration {
    std::time::Duration::from_secs(std::env::var("SC4E2E_WAIT_WALL_S").ok().and_then(|v| v.parse().ok()).unwrap_or(600))
}

/// Rounds of `close_any_modal` queued around a city load (`Game::load_dialog_closers`): each
/// round is about 28 pump turns, so 8 cover the ~200 frames a load and its first ticks take.
const LOAD_DIALOG_CLOSERS: usize = 8;

pub struct Game {
    pub k: Kernel,
    pub name: String,
    trail: RefCell<Vec<String>>,
    shots: Cell<u32>,
    /// `time::draw_while_running` override.
    pub(crate) draw_on_run: Cell<Option<bool>>,
}

impl Game {
    /// Boots the game to the region screen. Fails without game data (the `e2e_test!` macro skips
    /// before that).
    pub fn boot() -> Result<Game, String> {
        Game::boot_named("game")
    }

    pub fn boot_named(name: &str) -> Result<Game, String> {
        Game::boot_with_config(name, KernelConfig::default())
    }

    /// Boots with the HTML HUD of `theme` (`default`) over the game, driven on every frame without a GPU
    /// (`av_test::UiMode::Html`). Needs the `blitz-ui` feature; [`Game::boot`] keeps the classic UI.
    pub fn boot_with_ui(theme: &str) -> Result<Game, String> {
        let cfg = KernelConfig { ui: av_test::UiMode::Html(theme.to_owned()), ..KernelConfig::default() };
        Game::boot_with_config("game", cfg)
    }

    /// Boots with the kernel options `cfg`.
    pub fn boot_with_config(name: &str, cfg: KernelConfig) -> Result<Game, String> {
        let k = Kernel::boot(cfg)?;
        let g = Game {
            k,
            name: name.to_string(),
            trail: RefCell::new(Vec::new()),
            shots: Cell::new(0),
            draw_on_run: Cell::new(None),
        };
        g.note(format!("boot: region screen {}", g.k.on_region_screen()));
        Ok(g)
    }

    /// The machine has the game's data (a test may check before doing work outside `e2e_test!`).
    pub fn available() -> bool {
        av_test::game_data().is_some()
    }

    // ------------------------------------------------------------------------------------
    // The trail and failure context.

    /// Records an action for the failure report.
    pub fn note(&self, line: impl Into<String>) {
        let mut t = self.trail.borrow_mut();
        t.push(format!("[frame {}] {}", self.k.frame_count(), line.into()));
        if t.len() > 400 {
            t.drain(..100);
        }
    }

    /// `msg` with the last actions and the head of the window tree (what a failed test prints).
    pub fn explain(&self, msg: &str) -> String {
        let trail = self.trail.borrow();
        let last: Vec<&str> = trail.iter().rev().take(14).rev().map(|s| s.as_str()).collect();
        let tree = std::panic::catch_unwind(ui::tree_text).unwrap_or_else(|_| "(no window tree)".into());
        let head: Vec<&str> = tree.lines().take(40).collect();
        format!("{msg}\n--- last actions:\n{}\n--- window tree (first 40 rows):\n{}", last.join("\n"), head.join("\n"))
    }

    /// An error value with the context of [`Game::explain`].
    pub fn err<T>(&self, msg: impl AsRef<str>) -> Result<T, String> {
        Err(self.explain(msg.as_ref()))
    }

    /// The end-of-test check: no modal window left open.
    pub fn finish(&mut self) -> Result<(), String> {
        match self.modal() {
            Some(id) => self.err(format!("the test ended with modal window 0x{id:08x} open")),
            None => Ok(()),
        }
    }

    // ------------------------------------------------------------------------------------
    // Time.

    pub fn frames(&self, n: u32) {
        self.k.frames(n);
    }

    pub fn frame_count(&self) -> u64 {
        self.k.frame_count()
    }

    /// Frames until `pred` holds (checked before each), at most `max_frames`; an error naming
    /// `what` (with the window tree) otherwise.
    pub fn wait_until(&self, what: &str, max_frames: u32, mut pred: impl FnMut(&Game) -> bool) -> Result<(), String> {
        let t0 = std::time::Instant::now();
        let cap = wait_wall_cap();
        for i in 0..max_frames {
            if pred(self) {
                return Ok(());
            }
            if t0.elapsed() > cap {
                return self.err(format!(
                    "waiting for {what}: past the wall cap of {} s after {i} frames (SC4E2E_WAIT_WALL_S)",
                    cap.as_secs()
                ));
            }
            self.k.frame();
        }
        if pred(self) {
            return Ok(());
        }
        self.err(format!("timed out after {max_frames} frames waiting for {what}"))
    }

    /// Frames until the scheduled input is all delivered (at most 600 frames and the wall cap),
    /// then `extra` more. An error when input is still pending: a script that never drained
    /// means a click or key went nowhere (pitfall 7: it used to give up silently).
    pub fn settle(&self, extra: u32) -> Result<(), String> {
        self.wait_until("the scheduled input to be delivered", 600, |_| ui::pending() == 0)?;
        self.k.frames(extra);
        Ok(())
    }

    pub fn paused(&self) -> bool {
        ctx().try_simulator().is_some_and(|s| s.is_paused())
    }

    /// Pauses (SimSpeedPause is a toggle, so the kernel asks IsPaused first).
    pub fn pause(&self) {
        self.note("pause");
        self.k.pause();
    }

    pub fn resume(&self) {
        if self.paused() {
            self.note("resume");
            self.k.exec("SimSpeedPause");
        }
    }

    /// The simulator speed setting, None without a city.
    pub fn speed(&self) -> Option<crate::state::sim::SimSpeed> {
        self.city().speed().ok()
    }

    pub fn date(&self) -> Result<Date, String> {
        self.city().date()
    }

    // ------------------------------------------------------------------------------------
    // Where the game is.

    pub fn on_region_screen(&self) -> bool {
        self.k.on_region_screen()
    }

    pub fn in_city(&self) -> bool {
        self.k.in_city()
    }

    pub fn funds(&self) -> Result<i64, String> {
        self.k.funds().ok_or_else(|| "no city (funds)".to_string())
    }

    /// The class of the current view input control, e.g. `ids::tool::NETWORK`.
    pub fn current_tool(&self) -> Option<String> {
        av_test::lua::current_tool()
    }

    /// The id of the modal window on top, if any (only seen from inside a modal script; between
    /// frames the kernel's watchdog fails a test that left one open).
    pub fn modal(&self) -> Option<u32> {
        av_win::services::wm().and_then(|m| m.get_modal_win()).map(|w| w.get_id())
    }

    /// The window-tree trace block (`av_test::ui` module doc).
    pub fn ui_tree(&self) -> String {
        ui::tree_text()
    }

    pub fn windows(&self) -> Vec<Row> {
        ui::rows()
    }

    // ------------------------------------------------------------------------------------
    // Loading.

    /// `LoadRegion` of a region of the user dir, back at the region screen (leaving a city
    /// first).
    pub fn to_region(&self, region: &str) -> Result<(), String> {
        self.note(format!("to_region {region}"));
        if self.in_city() {
            self.k.quit_city()?;
        }
        // Loading the region that is already active does nothing, and a region's city list is built only when the region is initialised. A city file staged into the active region's folder is listed only after the region is activated again, as a player switching regions would (B0458, a harness cause). So another region is loaded first.
        if let Some(nation) = av_iface::ApplicationInterface::get_nation(&*self.k.app) {
            let active = nation.get_active_region_index();
            let name = |i: u32| nation.get_region(i).map(|r| r.get_name().as_str().to_string());
            if active >= 0 && name(active.cast_unsigned()).as_deref() == Some(region) {
                let n = nation.get_region_count().min(u64::from(u32::MAX)) as u32;
                if let Some(other) = (0..n).filter(|&i| i != active.cast_unsigned()).find_map(name) {
                    self.k.load_region(&other)?;
                }
            }
        }
        self.k.load_region(region)
    }

    /// Copies `GameData/Regions/<region>/<file>` into the temp user dir (the region screen lists
    /// it after the next `LoadRegion`).
    pub fn stage_city(&self, region: &str, file: &str) -> Result<(), String> {
        let src = self.k.game_data.join("Regions").join(region).join(file);
        let dst = self.k.user_dir.join("Regions").join(region);
        std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok(())
    }

    /// Popup dialogs on, as in a player's game. The headless kernel turns them off at boot.
    pub fn set_popups(&self, on: bool) {
        self.note(format!("popup dialogs {}", if on { "on" } else { "off" }));
        av_iface::ApplicationInterface::set_popup_dialogs_enabled(&*self.k.app, on);
    }

    /// The input that closes whatever dialog a city load opens while popups are on (the edge
    /// reconcile's mismatch question, a notice), spread over the load's frames: a dialog runs its
    /// loop inside the frame that opens it, so the input must be queued before it opens.
    /// `close_any_modal` is a no-op without a modal; a Cancel/No answer keeps the terrain as saved.
    pub(crate) fn load_dialog_closers() -> crate::input::Script {
        let mut s = crate::input::Script::new();
        for _ in 0..LOAD_DIALOG_CLOSERS {
            s = s.wait(8).close_any_modal();
        }
        s
    }

    /// Runs `load` (a city load) with popup dialogs on from before the load until a few frames after it, as a player's game has them, then off again.
    /// Why: the power simulator waits for message 0x6ac284f3 (posted by the regional city once its symmetric connections are created, after the edges-reconciled message 0xca63d517). The terrain's second animation tick with a view asks for the reconcile, and the reconcile returns at once with popups off, so a city loaded with them off never activates its power simulator (B0470: the monthly production stayed at the saved figure after the plants were gone). Turning them on only after the load's frames is too late: the tick comes a frame or two after the view is up. `with_closers` queues [`Game::load_dialog_closers`] first; the click paths append them to the click instead (they must come after it).
    /// In deterministic mode the kernel's takeover turns popups off again at the end of a city load or new-city request, before tick #2. `load` returns on the frame the city view is up (`frames_until` checks after each frame), so popups go back on here, with closers armed, before the frame of that tick runs.
    pub(crate) fn with_load_popups<T>(
        &self,
        with_closers: bool,
        load: impl FnOnce(&Game) -> Result<T, String>,
    ) -> Result<T, String> {
        self.set_popups(true);
        let queued = if with_closers { ui::schedule(Game::load_dialog_closers().ops()) } else { Ok(()) };
        let r = queued.and_then(|()| load(self));
        // The takeover cleared the pauses; the callers pause after this anyway. Paused here, the
        // closers' ~200 frames do not move the date of a city reloaded to check it came back as
        // saved (region_exit_reenter).
        if self.in_city() {
            self.pause();
        }
        self.rearm_popups_after_takeover();
        // The reconcile's tick and the 0x6ac284f3 post land within these frames.
        self.frames(10);
        let drained = self.settle(2);
        self.set_popups(false);
        let v = r?;
        drained?;
        Ok(v)
    }

    /// Popups back on right after a city load's takeover turned them off (see [`Game::with_load_popups`]), with the dialog closers armed again if the load's frames used them up: the edge reconcile may ask its mismatch question in the next frames.
    /// A load started by a click runs inside a frame, and the rest of that frame (the animation ticks catch up the virtual time the load took) can already reach the terrain's tick #2 with popups off: its edge-reconcile request (sent when a preference flag is set) then met the reconcile with popups off and did nothing. Harness divergence (the takeover's popups-off is the harness's, not the game's): the request is answered here, with the same reconcile the terrain's handler runs when no modal is open (arguments false, true, true), now that popups are on.
    fn rearm_popups_after_takeover(&self) {
        let ticks = ctx()
            .try_terrain()
            .and_then(|t| av_terrain::terrain::Terrain::concrete(&t))
            .map(|t| t.animation_ticks.get());
        self.set_popups(true);
        if ui::pending() == 0 {
            // A failure to queue only means no closer: a dialog left open fails the drain below.
            let _ = ui::schedule(Game::load_dialog_closers().ops());
        }
        let via_target = ctx().try_preferences().is_some_and(|p| p.u8_at(0x4ec) != 0);
        let modal = av_win::services::wm().is_some_and(|w| w.is_modal());
        if ticks == Some(2)
            && via_target
            && !modal
            && let Some(t) = ctx().try_terrain()
        {
            self.note("tick #2 ran with popups off: the edge reconcile it asked for runs now");
            t.reconcile_edges_with_neighboring_cities(false, true, true);
        }
    }

    /// Stages a city file, opens its region and the city `city` (its GetCityName) by the game's
    /// own LaunchCity, paused, with a few frames of settle. Popups are on during the load
    /// ([`Game::with_load_popups`]). `region::enter_city_by_click` is the click path to the same
    /// state.
    pub fn load_city_from_data(&self, region: &str, file: &str, city: &str) -> Result<(), String> {
        self.note(format!("load_city_from_data {region}/{file} as {city}"));
        self.stage_city(region, file)?;
        self.to_region(region)?;
        self.with_load_popups(true, |g| g.k.load_city(city).map(|_| ()))?;
        self.pause();
        self.frames(5);
        Ok(())
    }

    /// Opens the city `city` (its GetCityName) of the region on screen again, after a
    /// `quit_city`: the game's own LaunchCity with popups on during the load
    /// ([`Game::with_load_popups`]), paused, with a few frames of settle. A bare kernel load leaves
    /// popups off, the terrain never reconciles its edges, and the power, plumbing and neighbors
    /// simulators of the reloaded city stay idle.
    pub fn reload_city(&self, city: &str) -> Result<(), String> {
        self.note(format!("reload_city {city}"));
        self.with_load_popups(true, |g| g.k.load_city(city).map(|_| ()))?;
        self.pause();
        self.frames(5);
        Ok(())
    }

    /// Opens a city file kept in the repository (`scenarios/fixtures/`, made by the original):
    /// copied into the temp user dir's `Regions/<region>/<file_name>` (never opened in place: the
    /// game rewrites a city it saves), then the region and the city `city` as in
    /// [`Game::load_city_from_data`]. `src` is relative to the repository root.
    pub fn load_city_fixture(&self, region: &str, src: &str, file_name: &str, city: &str) -> Result<(), String> {
        self.note(format!("load_city_fixture {src} as {region}/{file_name} ({city})"));
        // The runtime CARGO_MANIFEST_DIR (cargo and nextest set it for test processes): no
        // compile-time path enters the binary (av_test build_hygiene).
        let root = std::env::var_os("CARGO_MANIFEST_DIR")
            .map(std::path::PathBuf::from)
            .and_then(|m| m.ancestors().nth(2).map(std::path::Path::to_path_buf))
            .ok_or("CARGO_MANIFEST_DIR is not set")?;
        let from = root.join(src);
        // The big-city saves were written by the retail game and are not shipped with the source:
        // without one, the test is skipped rather than failed.
        if !from.is_file() {
            return Err(crate::child::skip(format!("{src} is not in this checkout (scenarios/fixtures/README.md)")));
        }
        let dst = self.k.user_dir.join("Regions").join(region);
        std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        std::fs::copy(&from, dst.join(file_name)).map_err(|e| format!("{}: {e}", from.display()))?;
        self.to_region(region)?;
        // Popups on during the load, as in a player's game (B0470, `with_load_popups`).
        self.with_load_popups(true, |g| g.k.load_city(city).map(|_| ()))?;
        self.pause();
        self.frames(5);
        Ok(())
    }

    /// A new unfounded tile of the Timbuktu region (the smallest one on screen) by the region
    /// screen's own launch steps (no clicks, `Game::launch_open_empty_tile`; see `region` for the
    /// click path), then founded by commands: the fast base of the tests that are not about the
    /// region screen or the establish dialog. Paused.
    pub fn enter_new_city(&self) -> Result<(), String> {
        self.enter_new_city_named("Testville")
    }

    /// [`Game::enter_new_city`] with the city name `name`.
    pub fn enter_new_city_named(&self, name: &str) -> Result<(), String> {
        self.enter_new_city_on(name, None)
    }

    /// [`Game::enter_new_city_named`] on the unfounded tile `(rx, rz)` of size class `size_class`
    /// instead of the smallest one on screen. The tile decides the regional supply the city gets
    /// from its populated neighbours, so a test that depends on it names it.
    pub fn enter_new_city_named_at_tile(&self, name: &str, rx: i32, rz: i32, size_class: i32) -> Result<(), String> {
        self.enter_new_city_on(name, Some((rx, rz, size_class)))
    }

    /// The body of [`Game::enter_new_city_named`]: `tile` is `(rx, rz, size_class)`, or `None` for
    /// the smallest unfounded tile on screen.
    fn enter_new_city_on(&self, name: &str, tile: Option<(i32, i32, i32)>) -> Result<(), String> {
        match tile {
            Some((rx, rz, _)) => self.note(format!("enter_new_city {name} at tile {rx},{rz}")),
            None => self.note(format!("enter_new_city {name}")),
        }
        self.to_region("Timbuktu")?;
        // Popups on around the launch, as in a player's game: the power simulator waits for message 0x6ac284f3, which the edge reconcile only sends with popup dialogs on (B0470, `with_load_popups`).
        self.with_load_popups(true, |g| {
            match tile {
                Some((rx, rz, size_class)) => g.launch_empty_tile_at(rx, rz, size_class)?,
                None => g.launch_open_empty_tile()?,
            }
            g.wait_until("the city view", 300, |g| g.in_city())
        })?;
        self.found_city_fast(name)?;
        self.pause();
        self.frames(5);
        self.save_new_city()?;
        Ok(())
    }

    /// Saves a city that has no save path yet, so it gets one (pitfall 6: the reload invariant needs it). The city is written to a save path derived from its name and serial number in the region folder, regardless of the path passed in, and that path is set on the city.
    pub fn save_new_city(&self) -> Result<std::path::PathBuf, String> {
        if let Some(p) = self.k.city_save_path() {
            return Ok(p);
        }
        let hint = self.k.user_dir.join("Regions").join("first-save.sc4");
        let p = framework::string::EngineString::from_str(&hint.to_string_lossy());
        self.pause();
        if !self.k.app.save_city_with_name(&p, false) {
            return self.err("the first SaveCityWithName failed");
        }
        self.frames(2);
        match self.k.city_save_path() {
            Some(path) if path.exists() => Ok(path),
            other => {
                self.err(format!("after the first save the city's save path is {other:?} (missing or not written)"))
            }
        }
    }

    /// Names and establishes the open city with the script commands `SetCityName` and `SetCityEstablished` (the tools refuse an unestablished city: the zoning tool checks whether the city is established).
    pub fn found_city_fast(&self, name: &str) -> Result<(), String> {
        let r = self.k.exec(&format!("SetCityName \"{name}\""));
        if r.status != 0 {
            return self.err(format!("SetCityName status {}", r.status));
        }
        // The command's one parameter is a bool; `true` is the spelling the Lua scenarios use (scenarios/lua/play.lua found_new_city: SetCityEstablished true) and status 0 means `SetCityEstablished(true)` ran.
        let st = self.k.exec("SetCityEstablished true").status;
        if st != 0 {
            return self.err(format!("SetCityEstablished true: status {st}"));
        }
        // The commands change the CityInterface only; the city file's region record is the serialized
        // RegionalCity (type 0xca027edb, av_lib load_save_help_extra.rs:230), which keeps the
        // launch's "New City (N)" and unestablished, so the region would list the saved tile as
        // an empty one. The founding a player does updates it too; this setup does the same.
        if let Some(rc) = av_iface::ApplicationInterface::get_regional_city(&*self.k.app) {
            rc.set_city_name(&framework::string::EngineString::from_str(name));
            rc.set_established(true);
        }
        self.frames(2);
        if !self.established()? {
            return self.err("the city is not established after SetCityEstablished");
        }
        Ok(())
    }

    pub fn established(&self) -> Result<bool, String> {
        self.city().established()
    }

    /// The city's size in cells, X by Z.
    pub fn city_size(&self) -> Result<(u32, u32), String> {
        self.city().size_cells()
    }

    /// `Ok` when `cond` holds, else an error with `msg` and the failure context.
    pub fn ensure(&self, cond: bool, msg: impl AsRef<str>) -> Result<(), String> {
        if cond { Ok(()) } else { self.err(msg) }
    }

    /// Saves the city with the keyboard shortcut (`ctrl+s`) and, in case the game asks for a
    /// name first, Enter inside the dialog's loop. Returns every `.sc4` file under the user dir
    /// that changed since the call, oldest first (the city's own file, and neighbour files the
    /// save may rewrite).
    pub fn save_by_keys(&self) -> Result<Vec<PathBuf>, String> {
        use crate::input::Script;
        let start = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
        self.note("save_by_keys (ctrl+s)");
        let mut ops = ui::key_ops("ctrl+s")?;
        ops.extend(Script::new().wait(8).key("enter").ops());
        ui::schedule(ops)?;
        self.settle(20)?;
        let mut written: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        let mut stack = vec![self.k.user_dir.join("Regions")];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "sc4")
                    && let Ok(m) = e.metadata().and_then(|m| m.modified())
                    && m >= start
                {
                    written.push((m, p));
                }
            }
        }
        written.sort();
        if written.is_empty() {
            return self.err("ctrl+s wrote no .sc4 file under the user dir");
        }
        Ok(written.into_iter().map(|(_, p)| p).collect())
    }

    // ------------------------------------------------------------------------------------
    // Dumps and shots.

    /// The city's state dump (avenue::city_dump), parsed: funds, date, population, occupants,
    /// network counts, lots (`lot` records).
    pub fn dump(&self) -> Result<Block, String> {
        let text = dump_current_city(0, DumpOptions { extended: true, cells: false }).ok_or("no city to dump")?;
        parse_dump(&text).into_iter().next().ok_or_else(|| "empty dump".to_string())
    }

    /// The dump with one `cell X Z zone= net= occ=` record per non-empty cell (large).
    pub fn dump_cells(&self) -> Result<Block, String> {
        let text = dump_current_city(0, DumpOptions { extended: true, cells: true }).ok_or("no city to dump")?;
        parse_dump(&text).into_iter().next().ok_or_else(|| "empty dump".to_string())
    }

    /// The dump text itself, written to `path`.
    pub fn dump_to(&self, path: &Path) -> Result<(), String> {
        let text = dump_current_city(0, DumpOptions::default()).ok_or("no city to dump")?;
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// A PNG of the screen the last frame drew (the GUI; the 3D layer is black on the null GPU,
    /// `SC4TEST_GPU=1` composes it). Relative paths go under `target/av-e2e/shots/<test>/`.
    pub fn shot(&self, path: impl AsRef<Path>) -> Result<PathBuf, String> {
        let p = path.as_ref();
        let p = if p.is_absolute() { p.to_path_buf() } else { crate::child::out_dir("shots").join(&self.name).join(p) };
        self.frames(1);
        let (w, h) = self.k.gs.physical_size();
        av_test::lua::write_png(&p, w, h, &self.k.gs.screen_rgba())?;
        self.shots.set(self.shots.get() + 1);
        Ok(p)
    }

    /// The directory a test may write its own artifacts to.
    pub fn out(&self) -> PathBuf {
        crate::child::out_dir("artifacts").join(&self.name)
    }
}
