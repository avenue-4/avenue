//! The region screen is driven by the mouse: find the city tiles on screen, select one by hover, and open it with a double click.
//! The cursor over a tile selects it. The first press shows the tile's signpost and starts a timer. A second press on the same tile within the double-click time posts the launch command, which opens the regional city: a founded city loads its save, and an unfounded tile opens empty terrain.
//! Where a tile is on screen comes from the region view's own hit test (the image area and its opaque spans), scanned over the window. Nothing here guesses pixels.

use std::rc::Rc;

use av_test::ui::{self, Btn, Op};
use av_ui::win_region_screen::WinRegionScreen;

use crate::game::Game;

/// One city tile of the region view.
#[derive(Clone, Debug)]
pub struct Tile {
    /// The tile's position in the region (x, y).
    pub rx: i32,
    pub rz: i32,
    pub established: bool,
    pub name: Option<String>,
    /// The tile's footprint class (`size_class`: 0 small, 1 medium, 2 large).
    pub size_class: i32,
    /// A screen point inside the tile's opaque area (the centroid of its hits, snapped to one).
    pub point: (i32, i32),
    /// How many scanned points hit the tile (its visible size).
    pub hits: usize,
}

impl Game {
    fn region_screen(&self) -> Result<Rc<WinRegionScreen>, String> {
        let screen =
            self.k.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()).ok_or("no current screen")?;
        WinRegionScreen::concrete(&screen).ok_or_else(|| "not at the region screen".to_string())
    }

    /// The tiles of the active region that show on screen now.
    pub fn region_tiles(&self) -> Result<Vec<Tile>, String> {
        let rs = self.region_screen()?;
        let view = rs.region_view.borrow().clone().ok_or("the region screen has no region view")?;
        let cities = view.cities.borrow().clone();
        let region = av_iface::ApplicationInterface::get_nation(&*self.k.app)
            .and_then(|n| n.get_active_region())
            .ok_or("no active region")?;
        let mut hits: Vec<Vec<(i32, i32)>> = vec![Vec::new(); cities.len()];
        let step = 6;
        let mut y = 0;
        while y < av_test::H as i32 {
            let mut x = 0;
            while x < av_test::W as i32 {
                if let Some(c) = view.get_city_at_point(x, y)
                    && let Some(i) = cities.iter().position(|o| Rc::ptr_eq(o, &c))
                {
                    hits[i].push((x, y));
                }
                x += step;
            }
            y += step;
        }
        let mut out = Vec::new();
        for (c, pts) in cities.iter().zip(hits) {
            if pts.is_empty() {
                continue;
            }
            let (rx, rz) = (c.f8 as u32 as i32, (c.f8 >> 32) as u32 as i32);
            let rc = region.get_city(rx, rz);
            let established = rc.as_ref().is_some_and(|r| r.get_established());
            let name = rc.as_ref().filter(|_| established).map(|r| {
                let mut s = framework::string::EngineString::new();
                r.get_city_name(&mut s);
                s.as_str().to_string()
            });
            let n = pts.len() as i64;
            let (cx, cy) =
                (pts.iter().map(|p| p.0 as i64).sum::<i64>() / n, pts.iter().map(|p| p.1 as i64).sum::<i64>() / n);
            let point =
                *pts.iter().min_by_key(|p| (p.0 as i64 - cx).pow(2) + (p.1 as i64 - cy).pow(2)).expect("non-empty");
            out.push(Tile { rx, rz, established, name, size_class: c.byte_18 as i32, point, hits: pts.len() });
        }
        Ok(out)
    }

    /// The tile the region view has selected (the cursor's last hover), as (rx, rz).
    pub fn selected_tile(&self) -> Result<Option<(i32, i32)>, String> {
        let rs = self.region_screen()?;
        let view = rs.region_view.borrow().clone().ok_or("the region screen has no region view")?;
        let sel = view.get_selected_city();
        Ok(sel.map(|c| (c.f8 as u32 as i32, (c.f8 >> 32) as u32 as i32)))
    }

    /// Hovers the tile, presses once (the signpost), and with `double` presses again inside the
    /// double-click time (a few frames apart on the virtual clock).
    pub fn click_tile(&self, t: &Tile, double: bool) -> Result<(), String> {
        self.click_tile_then(t, double, &crate::input::Script::new())
    }

    /// [`Game::click_tile`] plus `script`, queued after the clicks (input for the dialogs the
    /// launch may open while the city loads).
    pub fn click_tile_then(&self, t: &Tile, double: bool, script: &crate::input::Script) -> Result<(), String> {
        self.schedule_tile_click(t, double, script)?;
        self.settle(4)?;
        let (x, y) = t.point;
        // A double click may already have left the region screen (the launch). The selection is only checked while the region screen is still current. After a double click the launch clears the selection, so only another tile being selected is an error.
        if !self.in_city()
            && let Ok(sel) = self.selected_tile()
            && sel != Some((t.rx, t.rz))
            && !(double && sel.is_none())
        {
            return self.err(format!("the hover on {x},{y} did not select tile {},{} (selected {sel:?})", t.rx, t.rz));
        }
        Ok(())
    }

    /// Queues the hover, the press and with `double` the second press on `t`, then `script`.
    fn schedule_tile_click(&self, t: &Tile, double: bool, script: &crate::input::Script) -> Result<(), String> {
        let (x, y) = t.point;
        self.note(format!("click_tile {},{} at {x},{y} double={double}", t.rx, t.rz));
        let mut ops = vec![
            (0, Op::Move(x, y)),
            (2, Op::Move(x, y)),
            (2, Op::Button(Btn::Left, true)),
            (1, Op::Button(Btn::Left, false)),
        ];
        if double {
            ops.extend([(3, Op::Button(Btn::Left, true)), (1, Op::Button(Btn::Left, false))]);
        }
        ops.extend(script.ops());
        ui::schedule(ops)
    }

    /// Double-clicks `t` with the load's dialog closers queued after the clicks, and runs frames
    /// only until the city view is up: [`Game::with_load_popups`] pauses and turns popups back on
    /// right then, and drains the closers after. Waiting for the closers here instead (as
    /// `click_tile_then` settles) ran ~200 frames of the loaded city unpaused, with popups off
    /// past the terrain's reconcile tick.
    fn launch_tile_by_click(&self, t: &Tile, what: &str) -> Result<(), String> {
        self.schedule_tile_click(t, true, &Game::load_dialog_closers())?;
        self.wait_until(what, 400, |g| g.in_city())
    }

    /// Opens the founded city `name` of the open region with clicks on its tile.
    pub fn enter_city_by_click(&self, name: &str) -> Result<(), String> {
        let tiles = self.region_tiles()?;
        let Some(t) = tiles.iter().find(|t| t.established && t.name.as_deref() == Some(name)) else {
            return self.err(format!(
                "no founded tile {name:?} on screen; tiles: {:?}",
                tiles.iter().map(|t| (t.rx, t.rz, t.established, t.name.clone())).collect::<Vec<_>>()
            ));
        };
        // Popups on while the city loads, as in a player's game (B0470, `Game::with_load_popups`);
        // the dialog closers follow the double click.
        let t = t.clone();
        self.with_load_popups(false, |g| g.launch_tile_by_click(&t, &format!("the city view of {name}")))?;
        self.pause();
        self.frames(5);
        Ok(())
    }

    /// The unfounded tile on screen that the click paths can reach: the smallest class, then the
    /// most visible. Tiles under the region screen's bottom panel and edges get no hover (a tile
    /// at 84,726 never selected): only points in the open middle of the 1024x768 screen count.
    fn open_empty_tile(&self) -> Result<Tile, String> {
        let tiles = self.region_tiles()?;
        let open = |t: &&Tile| (120..=900).contains(&t.point.0) && (80..=600).contains(&t.point.1);
        match tiles.iter().filter(|t| !t.established).filter(open).min_by_key(|t| (t.size_class, -(t.hits as i64))) {
            Some(t) => Ok(t.clone()),
            None => self.err("no unfounded tile on screen"),
        }
    }

    /// Launches the open unfounded tile of [`Game::open_empty_tile`] using the region screen's own steps for an unfounded tile: get or create the regional city with create, then launch it.
    /// Harness choice: `LaunchCity("", 0, empty)` walks the view's tiles in order and takes the first small one. In Timbuktu that is (0,6), off screen to the left, so the saved city was never on screen for `region_tiles` and the click paths.
    pub(crate) fn launch_open_empty_tile(&self) -> Result<(), String> {
        let t = self.open_empty_tile()?;
        self.launch_empty_tile_at(t.rx, t.rz, t.size_class)
    }

    /// Launches the unfounded tile `(rx, rz)` of size class `size_class` with the region screen's get-or-create and launch steps.
    pub(crate) fn launch_empty_tile_at(&self, rx: i32, rz: i32, size_class: i32) -> Result<(), String> {
        self.note(format!("launch empty tile {rx},{rz} (size class {size_class})"));
        let rs = self.region_screen()?;
        let mut city = rs.get_or_create_regional_city(rx, rz, size_class, true);
        if city.is_none() {
            return self.err(format!("GetOrCreateRegionalCity({rx}, {rz}) gave no city"));
        }
        if !rs.launch_regional_city(&mut city) {
            return self.err(format!("LaunchRegionalCity of tile {rx},{rz} failed"));
        }
        Ok(())
    }

    /// Opens an unfounded tile (the smallest on screen) with clicks. The city is then not
    /// established: found it with `found_city_by_ui` or `found_city_fast`.
    pub fn enter_empty_tile_by_click(&self) -> Result<(), String> {
        let t = self.open_empty_tile()?;
        // Popups on while the tile loads (B0470, `Game::with_load_popups`): without them the
        // edge reconcile never runs and the power simulator of the new city stays inactive.
        self.with_load_popups(false, |g| g.launch_tile_by_click(&t, "the city view of an empty tile"))?;
        Ok(())
    }

    /// Founds the open unestablished city through the establish dialog that the Mayor tab shows: click the tab, then, inside the dialog's modal loop, enter the city name, press Tab, enter the mayor name, and press Enter.
    /// Tab switches between the edit fields, and Enter ends the dialog when both names are valid.
    pub fn found_city_by_ui(&self, city: &str, mayor: &str) -> Result<(), String> {
        use crate::input::Script;
        if self.established()? {
            return self.err("the city is already established");
        }
        // The dialog opens with the city name field focused. A click on the mayor name field takes the mayor, because Tab did not move the focus headless. Its OK button accepts the dialog, because Enter alone did not end the dialog headless.
        let ok = format!("0x{:08x}", crate::ids::establish::OK);
        let mayor_field = format!("0x{:08x}", crate::ids::establish::MAYOR_NAME);
        let script = Script::new().wait(5).text(city).wait(2).tap(&mayor_field).wait(2).text(mayor).wait(2).tap(&ok);
        self.tap_then(crate::ids::tab::MAYOR, &script)?;
        self.frames(5);
        if !self.established()? {
            return self.err("the establish dialog did not establish the city");
        }
        let got = self.k.city_name().unwrap_or_default();
        if got != city {
            return self.err(format!("the city is named {got:?}, expected {city:?}"));
        }
        Ok(())
    }
}
