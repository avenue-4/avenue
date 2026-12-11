//! The HTML HUD (`default` theme) on a real game, headless, played through the platform's synthetic mouse.
//!
//! Only with `--features blitz-ui`; the default `it` binary stays classic and fast. The game boots with the HUD
//! forced on (`av_test::UiMode::Html`): its classic panels still exist but are gated off the screen and the input,
//! so every click here lands on the HUD the way a player's does. Each test runs its game in a child process.
//!
//! Lives in `tests/blitz_hud/` (like `plugins_dir`) so that `it.rs`'s `every_test_file_is_listed` does not see a
//! file it does not list.

mod crawler;

use av_e2e::{Btn, Game, child, e2e_hud_test, e2e_test};
use av_test::ui::{self, Op};
use av_ui::win_region_screen::WinRegionScreen;
use avenue::ui_bridge;
use crawler::{Crawler, Layout, Report};

/// The region screen of the game, while it is the current screen.
fn region_screen(g: &Game) -> Result<std::rc::Rc<WinRegionScreen>, String> {
    let screen = g.k.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()).ok_or("no current screen")?;
    WinRegionScreen::concrete(&screen).ok_or_else(|| "not at the region screen".to_string())
}

/// How many HUD elements match; zero while the HUD is not up.
fn count_or_zero(selector: &str) -> usize {
    ui_bridge::query(selector).map_or(0, |nodes| nodes.len())
}

/// Opens a new city under the HUD and waits for the city's HUD (its key bar).
fn enter_city(g: &Game) -> Result<(), String> {
    g.enter_new_city()?;
    g.hud().wait_for(".keys.build .key", 400)
}

e2e_hud_test!(
    /// The region screen under the HUD: the classic names stay off the map, while the map keeps its own straight grid
    /// and selection tint with nothing drawn over the tiles; the picked city's card has no reticle (W50B), and playing
    /// it closes the region's HUD.
    fn region_hud_smoke_and_picking(g) {
        let hud = g.hud();
        if !hud.enabled() {
            return g.err("the HUD is not enabled in a game booted with it");
        }
        hud.wait_up(300)?;
        g.to_region("Timbuktu")?;
        hud.wait_for("[data-city]", 300)?;
        let view = region_screen(g)?.region_view.borrow().clone().ok_or("no region view")?;
        if !view.hosted_labels() {
            return g.err("the classic city names are still on the map beside the HUD's tags");
        }
        if view.hosted_selection_tint() {
            return g.err("the map no longer tints the picked tile itself");
        }
        // The plate of a tag is what a player clicks. The key row hangs over the top of the map: a tag under it
        // cannot be clicked, so the first one below the row is.
        hud.click_clear(".tag .plate", 150.0)?;
        if let Err(e) = hud.wait_for(".card-pin button[data-key=play]", 60) {
            let tags = hud.query("[data-city]")?;
            return g.err(format!("{e}\ncalls: {:?}\ntags: {tags:?}", hud.recent_calls()));
        }
        let reticles = hud.count(".q-reticle")?;
        if reticles != 0 {
            return g.err(format!("a picked city shows {reticles} reticle(s) in the region"));
        }
        if view.get_selected_city().is_none() {
            return g.err("picking a tag picked no tile on the map");
        }
        let contours = count_or_zero(".outlines") + count_or_zero("svg.outline");
        if contours != 0 {
            return g.err(format!("the HUD draws {contours} contour(s) over the map"));
        }
        hud.wait_for(".card-pin button[data-key=play]", 20)?;
        hud.clear_calls();
        hud.click_to_enter_city("button[data-key=play]")?;
        g.frames(30);
        if count_or_zero("[data-city]") != 0 || count_or_zero(".card-pin") != 0 {
            return g.err("the region's HUD is still up after the city loaded");
        }
        if !hud.recent_calls().iter().any(|c| c.name == "region.act" && c.wired) {
            return g.err(format!("Play made no wired region.act call: {:?}", hud.recent_calls()));
        }
        Ok(())
    }
);

e2e_hud_test!(
    /// C1: a toolbar key that has just shown its tooltip takes the very first click.
    fn first_click_after_a_tooltip_fires(g) {
        enter_city(g)?;
        let hud = g.hud();
        let key = ".key[data-key=query]";
        // The tooltip shows after about 0.4 s of rest: 20 frames of 33 ms.
        hud.hover(key, 20)?;
        if count_or_zero(".tip") == 0 {
            return g.err("no tooltip after resting on the Query key for 20 frames");
        }
        hud.clear_calls();
        hud.click(key)?;
        let calls: Vec<_> = hud.recent_calls().into_iter().filter(|c| c.name == "tool.select").collect();
        if calls.len() != 1 || !calls[0].wired {
            return g.err(format!("the first click after the tooltip made {calls:?}, want one wired tool.select"));
        }
        Ok(())
    }
);

e2e_hud_test!(
    /// The city's controls: speed, pause, the build menus, the emergency dispatch menu, the budget, the advisors, the
    /// message log, the options and the day/night menu all do something, and no call is left unwired.
    fn city_controls_make_wired_calls(g) {
        enter_city(g)?;
        let hud = g.hud();
        hud.clear_calls();
        let mut clicked = Vec::new();
        let mut click = |sel: &str| -> Result<(), String> {
            hud.click(sel)?;
            clicked.push(sel.to_owned());
            Ok(())
        };
        // A new city opens in God mode; the mayor's keys come with Mayor mode.
        click(".modes button[data-mode=mayor]")?;
        hud.wait_for(".key[data-key=zones]", 40)?;
        // Speed and pause.
        click("button[data-speed=\"2\"]")?;
        g.frames(3);
        if g.paused() || g.speed().is_none() {
            return g.err(format!("the speed 2 key left the city paused or without a speed ({:?})", g.speed()));
        }
        click("button[data-speed=\"0\"]")?;
        if !g.paused() {
            return g.err("the pause key did not pause the city");
        }
        // A build menu opens its tray and closes again.
        click(".key[data-key=zones]")?;
        hud.wait_for("section.tray[data-menu=zones]", 20)?;
        click(".key[data-key=zones]")?;
        g.frames(3);
        if count_or_zero("section.tray[data-menu=zones]") != 0 {
            return g.err("the zones tray did not close on the second click of its key");
        }
        // The emergency key opens the dispatch menu: Police and Fire Dispatch.
        click(".key[data-key=emergency]")?;
        hud.wait_for("section.tray[data-menu=emergency]", 20)?;
        let tiles = hud.texts("section.tray[data-menu=emergency] .tile b")?;
        if !(tiles.iter().any(|t| t.contains("Police")) && tiles.iter().any(|t| t.contains("Fire"))) {
            return g.err(format!("the emergency menu offers {tiles:?}, want Police and Fire Dispatch"));
        }
        let tool_before = g.current_tool();
        click("section.tray[data-menu=emergency] .tile")?;
        g.frames(3);
        let dispatch_tool = g.current_tool();
        if dispatch_tool == tool_before {
            return g.err(format!("picking a dispatch tile left the tool at {tool_before:?}"));
        }
        click(".key[data-key=query]")?;
        g.frames(3);
        if g.current_tool() == dispatch_tool {
            return g.err(format!("the Query key left the dispatch tool {dispatch_tool:?} current"));
        }
        // The budget window, and the advisors, the message log and the options.
        click(".key[data-key=budget]")?;
        hud.wait_for(".budget", 20)?;
        // A loan taken from the Loans page pays into the city's funds.
        let funds_before = g.funds()?;
        click(".budget [data-tab=loans]")?;
        hud.wait_for(".budget .gr[data-loan] button", 20)?;
        click(".budget .gr[data-loan] button")?;
        g.frames(5);
        let funds_after = g.funds()?;
        if funds_after <= funds_before {
            return g.err(format!("taking a loan in the budget left the funds at {funds_before} -> {funds_after}"));
        }
        click(".budget .win-close")?;
        g.frames(3);
        if count_or_zero(".budget") != 0 {
            return g.err("the budget window is still up after its close button");
        }
        click(".key[data-key=advisors]")?;
        hud.wait_for("[data-panel=advisors]", 20)?;
        click("[data-panel=advisors] .panel-head .k")?;
        g.frames(3);
        if count_or_zero("[data-panel=advisors]") != 0 {
            return g.err("the advisors panel is still up after its close key");
        }
        click(".k[data-key=message-log]")?;
        hud.wait_for("[data-panel=advisors]", 20)?;
        click(".k[data-key=message-log]")?;
        click(".k[data-key=options]")?;
        click(".options-pop button:nth-child(3)")?;
        hud.wait_for(".options", 20)?;
        click(".options .win-close")?;
        g.frames(3);
        if count_or_zero(".options") != 0 {
            return g.err("the options window is still up after its close button");
        }
        // Day and night: the map block's key, and in God mode the build key's menu.
        click(".k[data-key=day-night]")?;
        click(".modes button[data-mode=god]")?;
        click(".key[data-key=daynight]")?;
        hud.wait_for("section.tray[data-menu=daynight]", 20)?;
        click("section.tray[data-menu=daynight] .tile")?;
        click(".modes button[data-mode=mayor]")?;
        hud.wait_for(".key[data-key=zones]", 40)?;
        hud.assert_all_wired()?;
        let names: Vec<String> = hud.recent_calls().into_iter().map(|c| c.name).collect();
        for want in ["sim.setSpeed", "tool.select", "city.setMode"] {
            if !names.iter().any(|n| n == want) {
                return g.err(format!("no {want} call among {names:?} after clicking {clicked:?}"));
            }
        }
        Ok(())
    }
);

e2e_hud_test!(
    /// Avenue-only. The options window switches the HUD between the key bar and the vertical layout while the
    /// city runs: the left rail opens a catalog, its tiles pick tools, the mouse wheel scrolls its lists instead
    /// of zooming the city, and the dock comes back.
    fn vertical_layout_switches_live(g) {
        enter_city(g)?;
        let hud = g.hud();
        hud.clear_calls();
        let pick_layout = |nth: u8| -> Result<(), String> {
            hud.click(".k[data-key=options]")?;
            hud.click(".options-pop button:nth-child(3)")?;
            hud.wait_for(".options [data-setting=hudLayout]", 20)?;
            hud.click(&format!(".options [data-setting=hudLayout] .sel button:nth-child({nth})"))?;
            g.frames(3);
            hud.click(".options .win-close")?;
            g.frames(3);
            Ok(())
        };
        pick_layout(2)?;
        hud.wait_for(".side-menu", 40)?;
        if count_or_zero(".bar") != 0 {
            return g.err("the key bar is still up in the vertical layout");
        }
        hud.click(".modes button[data-mode=mayor]")?;
        hud.wait_for(".side-menu [data-key=zones]", 40)?;
        hud.click(".side-menu [data-key=zones]")?;
        hud.wait_for("section.side-cat[data-menu=zones] .tile", 20)?;
        if count_or_zero("section.side-sub[data-menu=zones]") != 1 {
            return g.err("the zones submenu is not beside the catalog");
        }
        let tool_before = g.current_tool();
        hud.click("section.side-cat[data-menu=zones] .tile")?;
        g.frames(3);
        if g.current_tool() == tool_before {
            return g.err(format!("picking a zone tile in the sidebar left the tool at {tool_before:?}"));
        }
        // One notch of a real wheel over the menu's list moves its rows and leaves the camera where it was.
        let row_y = || -> Result<f32, String> {
            Ok(hud.query(".side-menu .side-list .key")?.first().ok_or("the menu has no keys")?.rect.y)
        };
        let zoomed = || count_or_zero(".map-pips b.on");
        let (before, zoom) = (row_y()?, zoomed());
        hud.hover(".side-menu .side-list", 2)?;
        ui::schedule([(0, Op::Wheel(-1.0))])?;
        g.frames(6);
        if row_y()? >= before || zoomed() != zoom {
            return g.err(format!(
                "a wheel notch over the menu: keys {before} -> {}, zoom pips {zoom} -> {}",
                row_y()?,
                zoomed()
            ));
        }
        // The dock's mayor keys work, and its search key floats the search beside the rail.
        hud.click(".vdock [data-key=advisors]")?;
        hud.wait_for("[data-panel=advisors]", 20)?;
        hud.click(".vdock [data-key=advisors]")?;
        hud.click(".side-menu [data-key=side-search]")?;
        hud.wait_for("section.side-cat.results .search.on", 20)?;
        hud.click(".side-menu [data-key=side-search]")?;
        hud.assert_all_wired()?;
        pick_layout(1)?;
        hud.wait_for(".keys.build .key", 40)?;
        if count_or_zero(".side-menu") != 0 {
            return g.err("the sidebar is still up after going back to the dock");
        }
        hud.assert_all_wired()
    }
);

/// One key pressed and released, with the text the system would insert for it.
fn key(scancode: u32, text: Option<&str>) -> [(u64, Op); 2] {
    [(0, Op::Key(scancode, true, text.map(str::to_owned))), (1, Op::Key(scancode, false, None))]
}

e2e_hud_test!(
    /// Real keys in the build menu's search: they edit the field, with a caret that moves, and none of them reaches the
    /// game (no tool, pause or speed change). A real trackpad scroll over a list moves it by the gesture's points.
    fn search_typing_and_trackpad_scrolling(g) {
        enter_city(g)?;
        let hud = g.hud();
        hud.click(".modes button[data-mode=mayor]")?;
        hud.wait_for(".keys.build [data-key=transport]", 40)?;
        hud.click(".keys.build [data-key=transport]")?;
        hud.wait_for(".tray .search", 40)?;
        hud.click(".tray .search")?;
        g.frames(3);
        let before = (g.current_tool(), g.paused(), g.speed());
        let send = |ops: &[(u64, Op)]| -> Result<(), String> {
            ui::schedule(ops.to_vec())?;
            g.frames(4);
            Ok(())
        };
        let text = || -> Result<String, String> { Ok(hud.texts(".tray .search .q")?.concat()) };
        let expect = |want: &str, after: &str| -> Result<(), String> {
            let got = text()?;
            if got == want { Ok(()) } else { g.err(format!("after {after} the field holds {got:?}, not {want:?}")) }
        };
        for (scancode, typed) in [(5, "b"), (20, "q"), (30, "1"), (44, " "), (55, ".")] {
            send(&key(scancode, Some(typed)))?;
        }
        expect("bq1 .", "typing")?;
        // Left, then Delete removes the full stop and types nothing; Home then Delete removes the first letter.
        send(&key(80, None))?;
        send(&key(76, Some("\u{7f}")))?;
        expect("bq1 ", "Delete")?;
        send(&key(74, None))?;
        send(&key(76, None))?;
        expect("q1 ", "Home and Delete")?;
        send(&key(77, None))?;
        send(&key(42, None))?;
        expect("q1", "End and Backspace")?;
        // Command + A, then a letter, replaces the text.
        send(&[(0, Op::Key(227, true, None))])?;
        send(&key(4, None))?;
        send(&[(0, Op::Key(227, false, None))])?;
        if hud.count(".tray .search .mark")? != 1 {
            return g.err("Command + A selects nothing");
        }
        send(&key(5, Some("b")))?;
        expect("b", "typing over the selection")?;
        let after = (g.current_tool(), g.paused(), g.speed());
        if after != before {
            return g.err(format!("typing reached the game: {before:?} -> {after:?}"));
        }
        send(&key(41, None))?;
        if hud.count(".tray .search.on")? != 0 {
            return g.err("Escape did not leave the field");
        }

        // The catalog runs the rail's full height, so the first civic group (a few police stations) fits its window
        // and has nothing to scroll; the parks are a list longer than it at any screen size.
        pick_layout(g, Layout::Vertical)?;
        hud.wait_for(".side-menu [data-key=civic]", 40)?;
        hud.click(".side-menu [data-key=civic]")?;
        hud.wait_for(".side-sub [data-group=parks]", 40)?;
        hud.click(".side-sub [data-group=parks]")?;
        hud.wait_for(".side-cat .cat-grid[data-group=parks] .tile", 40)?;
        g.frames(10);
        let height = |selector: &str| -> Result<f32, String> {
            Ok(hud.query(selector)?.first().ok_or_else(|| format!("no {selector}"))?.rect.height)
        };
        let (window, list) = (height(".side-cat .cat-body")?, height(".side-cat .cat-grid")?);
        if list < window + 13.0 {
            return g.err(format!("the parks list ({list}) is not 13 points longer than its window ({window})"));
        }
        let first = || -> Result<f32, String> {
            Ok(hud.query(".side-cat .tile")?.first().ok_or("the catalog is empty")?.rect.y)
        };
        let start = first()?;
        hud.hover(".side-cat .cat-body", 3)?;
        send(&[(0, Op::TrackpadScroll(0.0, -7.0)), (1, Op::TrackpadScroll(0.0, -6.0))])?;
        let moved = start - first()?;
        if (moved - 13.0).abs() > 0.5 {
            return g.err(format!("13 points of trackpad scroll moved the list {moved}"));
        }
        pick_layout(g, Layout::Horizontal)
    }
);

/// Switches the layout through the options window, as a player does.
fn pick_layout(g: &Game, layout: Layout) -> Result<(), String> {
    let hud = g.hud();
    let (nth, up) = match layout {
        Layout::Horizontal => (1, ".keys.build .key"),
        Layout::Vertical => (2, ".side-menu .key"),
        Layout::Region => return Err("the region view has no layout".to_string()),
    };
    hud.click(".k[data-key=options]")?;
    hud.click(".options-pop button:nth-child(3)")?;
    hud.wait_for(".options [data-setting=hudLayout]", 20)?;
    hud.click(&format!(".options [data-setting=hudLayout] .sel button:nth-child({nth})"))?;
    g.frames(3);
    hud.click(".options .win-close")?;
    hud.wait_for(up, 40)
}

e2e_hud_test!(
    /// Avenue-only. The region view's controls, then every build category, group and action key of the three modes in
    /// both layouts, lead to exactly their own menu, tool, panel or dialog.
    fn blitz_hud_exhaustive_menu_crawler(g) {
        let mut report = Report::default();
        let path = std::env::temp_dir().join("blitz_hud_crawler.txt");
        g.hud().wait_up(300)?;
        g.to_region("Timbuktu")?;
        g.hud().wait_for("[data-city]", 300)?;
        Crawler { g, layout: Layout::Region, report: &mut report }.region();
        std::fs::write(&path, report.text()).map_err(|e| e.to_string())?;
        g.enter_empty_tile_by_click()?;
        g.hud().wait_for(".keys.build .key", 400)?;
        for layout in [Layout::Horizontal, Layout::Vertical] {
            pick_layout(g, layout)?;
            Crawler { g, layout, report: &mut report }.unfounded_city();
        }
        g.found_city_fast("Crawlville")?;
        g.frames(30);
        for layout in [Layout::Horizontal, Layout::Vertical] {
            pick_layout(g, layout)?;
            Crawler { g, layout, report: &mut report }.city();
            std::fs::write(&path, report.text()).map_err(|e| e.to_string())?;
        }
        let unwired: Vec<_> = g.hud().recent_calls().into_iter().filter(|c| !c.wired).collect();
        if !report.failures.is_empty() || !unwired.is_empty() {
            return g.err(format!(
                "{} failure(s), unwired {unwired:?} (full report {}):\n{}",
                report.failures.len(),
                path.display(),
                report.failures.join("\n")
            ));
        }
        Ok(())
    }
);

e2e_test!(
    /// The classic native UI is the default: a game booted the ordinary way has no HUD, even in a build with the
    /// `blitz-ui` feature, and its classic buttons are the ones that take clicks.
    fn default_boot_keeps_the_classic_ui(g) {
        if ui_bridge::enabled() || ui_bridge::forced() {
            return g.err("Game::boot() has the HTML HUD on");
        }
        g.frames(30);
        if g.hud().is_up() {
            return g.err("a HUD is up over the classic UI");
        }
        g.enter_new_city()?;
        g.frames(10);
        if g.hud().is_up() || !ui_bridge::recent_calls().is_empty() {
            return g.err("the classic city has a HUD or HUD calls");
        }
        Ok(())
    }
);

// ---- Mods that break original saves -----------------------------------------------------------------------------------

/// The mods of the compatibility tests: the demo that declares `breaks_original_saves`.
const COMPAT_MODS: [(&str, &str); 1] =
    [("save_stamp_demo", include_str!("../../../../examples/mods/save_stamp_demo/mod.toml"))];
const COMPAT_DIALOG: &str = "[data-dialog=region-compat]";

/// A zip archive holding one stored `mod.toml`: what a `.citymod` with only a manifest is.
fn manifest_package(data: &[u8]) -> Vec<u8> {
    let name = b"mod.toml";
    let mut crc = u32::MAX;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    let crc = (!crc).to_le_bytes();
    let size = u32::try_from(data.len()).expect("small").to_le_bytes();
    let name_len = u16::try_from(name.len()).expect("short").to_le_bytes();
    let mut out = vec![0x50, 0x4b, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for part in [&crc[..], &size, &size, &name_len, &[0, 0], name, data] {
        out.extend_from_slice(part);
    }
    let central_at = u32::try_from(out.len()).expect("small");
    out.extend_from_slice(&[0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for part in [&crc[..], &size, &size, &name_len, &[0; 12], &[0; 4], name] {
        out.extend_from_slice(part);
    }
    let central_len = u32::try_from(out.len()).expect("small") - central_at;
    out.extend_from_slice(&[0x50, 0x4b, 5, 6, 0, 0, 0, 0, 1, 0, 1, 0]);
    for part in [&central_len.to_le_bytes()[..], &central_at.to_le_bytes(), &[0, 0]] {
        out.extend_from_slice(part);
    }
    out
}

/// Installs and enables [`COMPAT_MODS`] in folders of this process (runs in the child before the boot).
fn enable_compat_mods() {
    let root = std::env::temp_dir().join(format!("av-e2e-compat-{}", std::process::id()));
    let (mods, settings) = (root.join("Mods"), root.join("ModSettings"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&mods).expect("mods folder");
    std::fs::create_dir_all(&settings).expect("settings folder");
    let mut choices = av_mods::Choices::default();
    for (id, manifest) in COMPAT_MODS {
        std::fs::write(mods.join(format!("{id}.citymod")), manifest_package(manifest.as_bytes())).expect("package");
        choices.set_enabled(av_mods::ModId::new(id).expect("id"), true);
        choices.set_trusted(format!("{id}@0.1.0"), true);
    }
    av_mods::ChoiceStore::in_folder(&settings).save(&choices).expect("choices.toml");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &mods);
    }
    // SAFETY: as above.
    unsafe {
        std::env::set_var("AVENUE_MODS_SETTINGS", &settings);
    }
}

/// Founds and saves a city in Timbuktu, so the region holds a real city file, and goes back to the region, where the
/// compatibility question is up.
fn region_with_a_city(g: &Game) -> Result<(), String> {
    let hud = g.hud();
    hud.wait_up(300)?;
    g.enter_new_city()?;
    g.k.quit_city()?;
    hud.wait_for(COMPAT_DIALOG, 400)
}

/// The names in the backups folder of the test's user dir; none while there is no such folder.
fn backups(g: &Game) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(g.k.user_dir.join("RegionBackups")) else { return Vec::new() };
    entries.filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned())).collect()
}

/// Whether the folder is a backup still being written.
fn is_partial(name: &str) -> bool {
    std::path::Path::new(name).extension().is_some_and(|ext| ext == "tmp")
}

/// The `.sc4` files of a folder with their bytes.
fn city_files(dir: &std::path::Path) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
    let mut files = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("sc4")) {
            let name = path.file_name().ok_or("no name")?.to_string_lossy().into_owned();
            files.insert(name, std::fs::read(&path).map_err(|e| e.to_string())?);
        }
    }
    Ok(files)
}

/// Avenue-only. Cancel enters nothing, from the card and from the map's double click alike; "back up and continue"
/// copies the region with its city files intact, confirms, and only then enters the city.
#[test]
fn region_compat_cancel_stays_and_backup_copies_the_cities() {
    child::before_boot(enable_compat_mods);
    child::run_ui(
        concat!(module_path!(), "::region_compat_cancel_stays_and_backup_copies_the_cities"),
        "default",
        |g: &mut Game| -> Result<(), String> {
            region_with_a_city(g)?;
            let hud = g.hud();
            hud.click("[data-compat=cancel]")?;
            g.frames(90);
            g.ensure(count_or_zero(COMPAT_DIALOG) == 0, "Cancel did not close the dialog")?;
            g.ensure(!g.in_city() && backups(g).is_empty(), "Cancel entered a city or made a backup")?;

            hud.click_clear(".tag .plate", 150.0)?;
            hud.wait_for(".card-pin button[data-key=play]", 60)?;
            hud.click("button[data-key=play]")?;
            hud.wait_for(COMPAT_DIALOG, 60)?;
            g.frames(30);
            g.ensure(!g.in_city(), "Play entered the city past the unanswered warning")?;
            hud.click("[data-compat=cancel]")?;
            g.frames(30);
            g.ensure(!g.in_city() && count_or_zero(COMPAT_DIALOG) == 0, "Cancel after Play did not stay")?;

            // The map's own double click on a tile enters a city without any HUD key: it must ask too.
            hud.click(".card-pin [data-key=unpick]")?;
            hud.wait_for(".tag .dot", 60)?;
            let (x, y) = hud.centre(".tag .dot")?;
            g.frames(60);
            ui::schedule(ui::click_ops(x, y, Btn::Left))?;
            g.settle(4)?;
            ui::schedule(ui::click_ops(x, y, Btn::Left))?;
            g.settle(4)?;
            hud.wait_for(COMPAT_DIALOG, 60)?;
            g.frames(30);
            g.ensure(!g.in_city(), "a double click on the map entered the city past the warning")?;

            let region = g.k.user_dir.join("Regions").join("Timbuktu");
            let cities = city_files(&region)?;
            g.ensure(!cities.is_empty(), "the region holds no city file to back up")?;
            hud.click("[data-compat=backup]")?;
            hud.wait_for("[data-compat=proceed]", 5000)?;
            g.ensure(!g.in_city(), "the city was entered before the confirmation")?;
            let made = backups(g);
            g.ensure(
                made.len() == 1 && made[0].starts_with("Timbuktu-") && !is_partial(&made[0]),
                format!("the backups are {made:?}"),
            )?;
            let copy = g.k.user_dir.join("RegionBackups").join(&made[0]);
            g.ensure(city_files(&copy)? == cities, "the backup's city files differ from the region's")?;
            let shown = hud.texts(".compat-path")?.concat();
            g.ensure(shown.contains(&made[0]), format!("the confirmation says {shown:?}"))?;
            hud.click_to_enter_city("[data-compat=proceed]")?;
            g.ensure(g.in_city(), "Continue did not enter the city")?;
            hud.assert_all_wired()
        },
    );
}
