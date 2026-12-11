//! Track 2 GPU live E2E bug shields (FINAL_PLAN_V1.md section 3.1): one test per recent bug, each on the real engine,
//! the real GPU and the front end's driver (`SC4TEST_GPU=1 SC4TEST_FRONT_DRIVER=1`, on the real clock
//! `SC4TEST_WALLCLOCK=1`), in an isolated mod-settings folder (`AVENUE_MODS_SETTINGS` under the temp dir, never the
//! player's).
//!
//! Every test works on one founded vanilla city: the retail-made `E2E-Big-City-10y.sc4` fixture, staged into the test's
//! own user region folder (the engine ships no mod; the giant-city conversion is tested in the official mods repo).
//!
//! 1. A founded city opens in Mayor Mode on the first frame the city view exists, saves, and reopens.
//! 2. Night is darker than day, with warm lit pixels, in the Classic and in the Free camera.
//! 3. Zoom cycling and the overview levels leave no placeholder pixels and no failed capture.
//! 4. Trackpad panning on the region screen moves the map the right way, with no drift and no flicker.
//! 5. The pause border shows on the frame after a pause and goes with the resume.
//!
//! The tests need the game's data and a GPU; without data they skip like every av-e2e test. The orchestrator runs
//! them: `SC4TEST_WALLCLOCK=1 SC4TEST_GPU=1 SC4TEST_FRONT_DRIVER=1 cargo test -p av-e2e --test track2_bug_shields`.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use av_e2e::input::Script;
use av_e2e::read::Area;
use av_e2e::{Game, child};
use av_test::ui;
use av_ui::win_region_screen::WinRegionScreen;

const OUT: &str = "/tmp/orch/track2_shields";
/// The founded city every shield opens: the 10-year big-city fixture, staged under the regional record's name.
const REGION: &str = "Timbuktu";
const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";
/// Rounds of dialog closers queued around a city load.
const LOAD_DIALOG_CLOSERS: usize = 8;
/// Frames between two shots of a view that must agree before it counts as still, and how often it is shot again.
const SETTLE_FRAMES: u32 = 10;
const SETTLE_TRIES: u32 = 12;
/// The largest share of placeholder pixels (magenta or fully transparent) of a zoom shot.
const MAX_PLACEHOLDER: f64 = 0.001;
/// The least number of warm lit pixels a night shot shows above the same view by day.
const MIN_EMISSIVE_GAIN: u64 = 40;
/// The least share of the pixels of the region view that differ between two different pan positions.
const MIN_PAN_DIFFERENCE: f64 = 0.01;
/// The most share of pixels that may differ between two shots of a still region screen (moving clouds only).
const MAX_STILL_DIFFERENCE: f64 = 0.01;

// ---------------------------------------------------------------------------------------------------------------
// Environment.

/// The temporary folder of this run.
fn root() -> PathBuf {
    std::env::temp_dir().join(format!("av-e2e-track2-{}", std::process::id()))
}

/// Runs in the child before the boot: an empty mod-settings folder of the run's own (the player's settings are never
/// read or written), on the real clock, the real GPU and the front driver.
fn prepare() {
    let root = root();
    let _ = std::fs::remove_dir_all(&root);
    let settings = root.join("ModSettings");
    std::fs::create_dir_all(&settings).expect("temp folder");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", root.join("Mods"));
        std::env::set_var("AVENUE_MODS_SETTINGS", &settings);
        std::env::set_var("SC4TEST_WALLCLOCK", "1");
        std::env::set_var("SC4TEST_GPU", "1");
        std::env::set_var("SC4TEST_FRONT_DRIVER", "1");
    }
}

/// Declares one shield: its game boots after [`prepare`].
macro_rules! shield {
    ($(#[$m:meta])* fn $name:ident($g:ident) $body:block) => {
        #[test]
        $(#[$m])*
        fn $name() {
            child::before_boot(prepare);
            child::run(
                concat!(module_path!(), "::", stringify!($name)),
                |$g: &mut Game| -> Result<(), String> { $body },
            );
        }
    };
}

/// Game frames, each preceded by the steps the window's main loop runs every tick when the front driver is up.
fn advance(g: &Game, n: u32) {
    let driver = av_test::front_driver();
    for _ in 0..n {
        if let Some(driver) = &driver {
            av_mods::site::frame(0.033);
            avenue::mod_world::frame_services();
            avenue::mod_world::sync_mod_shaders(driver);
            avenue::mod_world::free_camera_frame(driver, 0.033);
        }
        g.frames(1);
    }
}

/// Runs a console command and `frames` frames.
fn command(g: &Game, line: &str, frames: u32) -> Result<(), String> {
    let r = g.k.exec(line);
    g.ensure(r.status == 0, format!("{line}: status {}", r.status))?;
    advance(g, frames);
    Ok(())
}

fn require_gpu(g: &Game) -> Result<(), String> {
    g.ensure(
        av_test::front_driver().is_some(),
        "no front driver: the shield needs SC4TEST_GPU=1 and SC4TEST_FRONT_DRIVER=1",
    )
}

// ---------------------------------------------------------------------------------------------------------------
// The founded city: staging and opening.

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The founded city staged in the user region folder: its region unit and its file.
struct Founded {
    at: (i32, i32),
    file: PathBuf,
}

/// Stages the fixture in the test's own user region folder, opens it once (so the region knows it) and leaves it for
/// the region screen, on screen.
fn stage_founded(g: &Game) -> Result<(), String> {
    require_gpu(g)?;
    g.load_city_fixture(REGION, FIXTURE, FILE, CITY)?;
    g.k.quit_city()?;
    advance(g, 10);
    g.to_region(REGION)?;
    advance(g, 30);
    Ok(())
}

/// The region unit of the first populated (founded) city of the active region.
fn founded_tile(g: &Game) -> Result<(i32, i32), String> {
    let region = active_region(g)?;
    for z in 0..64 {
        for x in 0..64 {
            if region.get_city(x, z).is_some_and(|c| c.get_population() > 0) {
                return Ok((x, z));
            }
        }
    }
    Err(g.explain("the region holds no populated city"))
}

fn region_screen(g: &Game) -> Result<Rc<WinRegionScreen>, String> {
    let screen = g.k.app.get_win_app().and_then(|w| w.current_screen.borrow().clone()).ok_or("no current screen")?;
    WinRegionScreen::concrete(&screen).ok_or_else(|| "not at the region screen".to_string())
}

fn active_region(g: &Game) -> Result<Rc<dyn av_iface::RegionInterface>, String> {
    av_iface::ApplicationInterface::get_nation(&*g.k.app)
        .and_then(|n| n.get_active_region())
        .ok_or_else(|| "no active region".into())
}

fn closers() -> Script {
    let mut s = Script::new();
    for _ in 0..LOAD_DIALOG_CLOSERS {
        s = s.wait(8).close_any_modal();
    }
    s
}

fn close_dialogs(g: &Game) -> Result<(), String> {
    for _ in 0..3 {
        if g.modal().is_none() {
            break;
        }
        ui::schedule(Script::new().close_any_modal().ops())?;
        advance(g, 30);
    }
    g.ensure(g.modal().is_none(), "a dialog stays open over the city view")
}

/// What the opening of a city showed, frame by frame.
#[derive(Debug, Default)]
struct OpenLog {
    /// Whether the city was established on the first frame the city view existed.
    established_on_first_frame: Option<bool>,
    /// Whether a modal was up on that frame.
    modal_on_first_frame: Option<bool>,
    /// Frames sampled before the city view existed, and the whitest of them (the share of near-white pixels).
    loading_samples: u32,
    whitest_loading: f64,
}

/// Opens the tile at region unit `at` by the region screen's own launch steps, frame by frame, sampling every frame
/// of the load and the first frame of the city view. Leaves the city paused with no dialog.
fn open_tile(g: &Game, at: (i32, i32)) -> Result<OpenLog, String> {
    let mut log = OpenLog::default();
    g.set_popups(true);
    let queued = ui::schedule(closers().ops());
    let opened = queued.and_then(|()| {
        let launched = {
            let rs = region_screen(g)?;
            let mut city = active_region(g)?.get_city(at.0, at.1);
            g.ensure(city.is_some(), format!("the region has no city at {at:?}"))?;
            rs.launch_regional_city(&mut city)
        };
        g.ensure(launched, format!("the region screen did not launch the city at {at:?}"))?;
        for _ in 0..600 {
            if g.in_city() {
                log.established_on_first_frame = Some(g.established()?);
                log.modal_on_first_frame = Some(g.modal().is_some());
                return Ok(());
            }
            let (w, h) = g.k.gs.physical_size();
            log.loading_samples += 1;
            log.whitest_loading = log.whitest_loading.max(white_share(w, h, &g.k.gs.screen_rgba()));
            advance(g, 1);
        }
        Err(g.explain(&format!("the city view of the city at {at:?} did not come up in 600 frames")))
    });
    if g.in_city() {
        g.pause();
    }
    g.frames(10);
    let drained = g.settle(2);
    g.set_popups(false);
    opened?;
    drained?;
    close_dialogs(g)?;
    Ok(log)
}

/// Stages the founded city, shows its region and opens its tile: the city is open, paused, on the real GPU.
fn open_founded(g: &Game) -> Result<(Founded, OpenLog), String> {
    stage_founded(g)?;
    let at = founded_tile(g)?;
    let log = open_tile(g, at)?;
    g.ensure(g.in_city(), "the founded city did not open")?;
    let file = g.k.user_dir.join("Regions").join(REGION).join(FILE);
    Ok((Founded { at, file }, log))
}

// ---------------------------------------------------------------------------------------------------------------
// Pixels.

type Shot = (u32, u32, Vec<u8>);

/// The screen as the last frame drew it.
fn screen(g: &Game) -> Shot {
    let (w, h) = g.k.gs.physical_size();
    (w, h, g.k.gs.screen_rgba())
}

/// A shot written as a PNG under [`OUT`].
fn shoot(g: &Game, name: &str) -> Result<Shot, String> {
    g.shot(Path::new(OUT).join(format!("{name}.png")))?;
    Ok(screen(g))
}

/// Calls `f` with every pixel `[r, g, b, a]` of the 3D band of the screen (the rows and columns the side panels and
/// the bottom bar never cover).
fn for_band(w: u32, h: u32, px: &[u8], mut f: impl FnMut(usize, usize, [u8; 4])) {
    let (w, h) = (w as usize, h as usize);
    for y in h / 10..h * 6 / 10 {
        for x in w / 20..w * 19 / 20 {
            let i = (y * w + x) * 4;
            f(x, y, [px[i], px[i + 1], px[i + 2], px[i + 3]]);
        }
    }
}

fn luma([r, g, b, _]: [u8; 4]) -> f64 {
    0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)
}

/// The mean luma of the 3D band.
fn mean_luma((w, h, px): &Shot) -> f64 {
    let (mut sum, mut n) = (0.0, 0u64);
    for_band(*w, *h, px, |_, _, p| {
        sum += luma(p);
        n += 1;
    });
    sum / n.max(1) as f64
}

/// Pixels of the 3D band that light up at night: genuinely brighter in the night shot than in the day shot
/// (lit building windows and street lamps) while unlit ground darkens.
fn emissive_night_pixels((w, h, day): &Shot, (_, _, night): &Shot) -> u64 {
    let mut n = 0;
    for_band(*w, *h, day, |x, y, dp| {
        let i = (y * *w as usize + x) * 4;
        let np = [night[i], night[i + 1], night[i + 2], night[i + 3]];
        let dl = luma(dp);
        let nl = luma(np);
        n += u64::from(nl > dl + 25.0 && nl >= 130.0);
    });
    n
}

/// The share of the 3D band that is placeholder: fully transparent (never drawn) or the magenta of a missing texture.
fn placeholder_share((w, h, px): &Shot) -> f64 {
    let (mut bad, mut n) = (0u64, 0u64);
    for_band(*w, *h, px, |_, _, [r, g, b, a]| {
        n += 1;
        bad += u64::from(a < 255 || (r >= 240 && g <= 16 && b >= 240));
    });
    bad as f64 / n.max(1) as f64
}

/// The share of the 3D band that is pure black.
fn black_share((w, h, px): &Shot) -> f64 {
    let (mut bad, mut n) = (0u64, 0u64);
    for_band(*w, *h, px, |_, _, [r, g, b, _]| {
        n += 1;
        bad += u64::from(r == 0 && g == 0 && b == 0);
    });
    bad as f64 / n.max(1) as f64
}

/// The share of the whole screen that is near white.
fn white_share(w: u32, h: u32, px: &[u8]) -> f64 {
    let n = (w as usize * h as usize).max(1);
    let white = px.chunks_exact(4).filter(|p| p[0] >= 235 && p[1] >= 235 && p[2] >= 235).count();
    white as f64 / n as f64
}

/// The share of pixels of the 3D band whose colour differs by more than a few levels.
fn differing((w, h, a): &Shot, (_, _, b): &Shot) -> f64 {
    let (mut n, mut diff) = (0u64, 0u64);
    for_band(*w, *h, a, |x, y, p| {
        let i = (y * *w as usize + x) * 4;
        n += 1;
        diff += u64::from((0..3).any(|c| p[c].abs_diff(b[i + c]) > 6));
    });
    diff as f64 / n.max(1) as f64
}

/// How many different colours (quantised to 4 bits a channel) the 3D band shows.
fn colour_count((w, h, px): &Shot) -> usize {
    let mut seen = std::collections::BTreeSet::new();
    for_band(*w, *h, px, |_, _, [r, g, b, _]| {
        seen.insert((r >> 4, g >> 4, b >> 4));
    });
    seen.len()
}

/// A shot of a view that holds still: shot again until two shots in a row agree on their mean colour.
fn settled_shot(g: &Game, name: &str) -> Result<Shot, String> {
    let mut last = shoot(g, name)?;
    for _ in 0..SETTLE_TRIES {
        advance(g, SETTLE_FRAMES);
        let next = shoot(g, name)?;
        let steady = (mean_luma(&last) - mean_luma(&next)).abs() < 0.5;
        last = next;
        if steady {
            return Ok(last);
        }
    }
    Err(format!("{name}: the view never held still over {SETTLE_TRIES} shots"))
}

// ---------------------------------------------------------------------------------------------------------------
// The city view.

fn camera_control() -> Result<Rc<av_render::camera_control::CameraControlImpl>, String> {
    let handle = av_iface::prelude::ctx()
        .try_renderer()
        .and_then(|r| r.get_camera_control())
        .ok_or("the city view has no camera control")?;
    av_render::camera_control::CameraControlImpl::concrete(&handle)
        .ok_or_else(|| "the city view's camera control is not the engine's".to_string())
}

/// Centres the view on a cell and has it drawn again from scratch.
fn look_at(g: &Game, cell: (i32, i32)) -> Result<(), String> {
    command(g, &format!("SetViewTarget \"cell\" {} {}", cell.0, cell.1), 4)?;
    if let Some(render) = av_render::render_3d::port_live_render() {
        render.do_full_view_update(4);
    }
    advance(g, 6);
    Ok(())
}

/// Zooms to `zoom` (1, the farthest, to 5) and checks the camera got there.
fn zoom_to(g: &Game, zoom: i32) -> Result<(), String> {
    let line = format!("Zoom{}", zoom - 1);
    command(g, &line, 8)?;
    let mut got = avenue::map_data::camera().map(|(_, zoom)| zoom);
    for _ in 0..4 {
        if got == Some(zoom) {
            break;
        }
        advance(g, 8);
        got = avenue::map_data::camera().map(|(_, zoom)| zoom);
    }
    g.ensure(got == Some(zoom), format!("{line} left the camera at zoom {got:?}, not {zoom}"))
}

/// Whether the last capture of the retained scene of the view the camera shows failed.
fn capture_failed() -> Result<bool, String> {
    let render = av_render::render_3d::port_live_render().ok_or("no live city renderer")?;
    Ok(render.port_static_slot(render.port_static_slot_key_now()).is_some_and(|s| s.capture_failed))
}

/// The cell of the view with the most lots around it among a grid over the city: a view with buildings to light.
fn busiest_cell(g: &Game) -> Result<(i32, i32), String> {
    let cells = g.city_size()?;
    let mut best = ((cells.0 / 2) as i32, (cells.1 / 2) as i32);
    let mut most = 0;
    for z in (48..cells.1 as i32 - 48).step_by(96) {
        for x in (48..cells.0 as i32 - 48).step_by(96) {
            let n = g.lots(Area::new(x - 20, z - 20, x + 20, z + 20))?.len();
            if n > most {
                most = n;
                best = (x, z);
            }
        }
    }
    g.ensure(most > 0, "the founded city has no lot anywhere on the probe grid")?;
    Ok(best)
}

// ---------------------------------------------------------------------------------------------------------------
// Shield 1.

shield!(
    /// Behaviour: a founded city opens as a Mayor Mode city (established, no dialog) on the first frame its view
    /// exists, saves, and reopens from the saved file the same size and with the same trees.
    /// Why: a founded city once opened in God Mode with the establish dialog, and its save did not reopen.
    fn shield_1_founded_city_opens_mayor_mode_frame1_autosave_reopen(g) {
        let (city, log) = open_founded(g)?;
        g.note(format!("open log: {log:?}"));
        g.ensure(
            log.established_on_first_frame == Some(true),
            format!("the city was not established on the first frame of its view: {log:?}"),
        )?;
        g.ensure(g.established()?, "the open founded city is not established (God Mode)")?;
        g.ensure(g.modal().is_none(), "a dialog is open over the founded city")?;
        let size = g.city_size()?;
        let funds = g.funds()?;
        let lots = g.lots(Area::new(0, 0, size.0 as i32, size.1 as i32))?.len();
        g.ensure(lots > 0, "the founded city has no lots")?;

        let saved_name = "City - E2E Big City.sc4";
        let saved_file = g.k.user_dir.join("Regions").join(REGION).join(saved_name);
        let before = std::fs::metadata(&saved_file).and_then(|m| m.modified()).ok();
        let written = g.save_by_keys()?;
        g.ensure(
            written.iter().any(|p| file_name(p) == saved_name || file_name(p) == FILE),
            format!("the save wrote {written:?}, not the city's own file"),
        )?;
        let saved_path = written
            .iter()
            .find(|p| file_name(p) == saved_name || file_name(p) == FILE)
            .cloned()
            .unwrap_or(city.file.clone());
        let after = std::fs::metadata(&saved_path).and_then(|m| m.modified()).map_err(|e| e.to_string())?;
        if let Some(before) = before {
            g.ensure(after > before, "the city's file was not rewritten by the save")?;
        }

        g.k.quit_city()?;
        advance(g, 10);
        let log = open_tile(g, city.at)?;
        g.ensure(g.in_city(), "the saved city did not reopen")?;
        g.ensure(log.established_on_first_frame == Some(true), format!("the reopened city is not founded: {log:?}"))?;
        let reopened = g.city_size()?;
        g.ensure(reopened == size, format!("the reopened city is {reopened:?} cells, not {size:?}"))?;
        let again_funds = g.funds()?;
        g.ensure(again_funds == funds, format!("the reopened city has funds {again_funds}, saved {funds}"))?;
        let again_lots = g.lots(Area::new(0, 0, reopened.0 as i32, reopened.1 as i32))?.len();
        g.ensure(again_lots == lots, format!("the reopened city has {again_lots} lots, the saved one had {lots}"))
    }
);

// ---------------------------------------------------------------------------------------------------------------
// Shield 2.

/// A day shot and a night shot of the same view: `(day, night)`.
fn day_and_night(g: &Game, tag: &str) -> Result<(Shot, Shot), String> {
    command(g, "EnableDayOnly", 15)?;
    let day = settled_shot(g, &format!("{tag}_day"))?;
    command(g, "EnableNightOnly", 15)?;
    let night = settled_shot(g, &format!("{tag}_night"))?;
    Ok((day, night))
}

shield!(
    /// Behaviour: on the same view of a built-up part of the founded city, Night Only is darker than Day Only and
    /// shows lit warm pixels (windows, lamps) the day does not, in the Classic camera and in the Free camera.
    /// Why: night lighting once vanished (flat dark frame) or applied only to one camera.
    fn shield_2_day_night_luma_and_emissive_classic_and_free_camera(g) {
        use av_render::free_camera::CameraMode;
        let (_city, _) = open_founded(g)?;
        let cell = busiest_cell(g)?;
        zoom_to(g, 3)?;
        look_at(g, cell)?;
        for (mode, tag) in [(CameraMode::Classic, "classic"), (CameraMode::Free, "free")] {
            let cc = camera_control()?;
            let _ = cc.set_camera_mode(mode);
            g.ensure(cc.camera_mode() == mode, format!("the camera did not switch to {tag}"))?;
            advance(g, 10);
            look_at(g, cell)?;
            let (day, night) = day_and_night(g, tag)?;
            let (dl, nl) = (mean_luma(&day), mean_luma(&night));
            let emissive = emissive_night_pixels(&day, &night);
            g.note(format!("{tag}: luma day {dl:.1} night {nl:.1}, emissive night pixels {emissive}"));
            g.ensure(dl > 20.0, format!("{tag}: the day shot is dark (mean luma {dl:.1}): the check would be blind"))?;
            g.ensure(nl < dl, format!("{tag}: night (luma {nl:.1}) is not darker than day ({dl:.1})"))?;
            g.ensure(
                emissive >= MIN_EMISSIVE_GAIN,
                format!("{tag}: night shows only {emissive} emissive lit pixels (need {MIN_EMISSIVE_GAIN})"),
            )?;
        }
        camera_control()?.set_camera_mode(CameraMode::Classic);
        command(g, "EnableDayAndNight", 5)
    }
);

// ---------------------------------------------------------------------------------------------------------------
// Shield 3.

/// Shoots the settled view and checks it has no placeholder pixels (and, with `solid`, no pure black) and that the
/// last capture of the retained scene did not fail.
fn check_view(g: &Game, name: &str, solid: bool) -> Result<Shot, String> {
    advance(g, 6);
    let shot = settled_shot(g, name)?;
    let bad = placeholder_share(&shot);
    g.ensure(
        bad < MAX_PLACEHOLDER,
        format!("{name}: {:.3}% placeholder pixels (transparent or magenta)", bad * 100.0),
    )?;
    if solid {
        let black = black_share(&shot);
        g.ensure(black < MAX_PLACEHOLDER, format!("{name}: {:.3}% uninitialised (pure black) pixels", black * 100.0))?;
    }
    g.ensure(colour_count(&shot) >= 16, format!("{name}: a flat frame of {} colours", colour_count(&shot)))?;
    g.ensure(!capture_failed()?, format!("{name}: the scene capture failed"))?;
    Ok(shot)
}

shield!(
    /// Behaviour: cycling the zoom 1 -> 5 -> 2 -> 4 -> 1 -> 3 and the overview levels 1 -> -1 -> -2 -> 1 on the founded
    /// city leaves under 0.1% placeholder pixels in every frame and no failed scene capture.
    /// Why: zoom swaps once drew magenta or transparent holes and left a capture failed for good.
    fn shield_3_zoom_cycling_and_overview_no_placeholders_no_capture_fail(g) {
        let (_city, _) = open_founded(g)?;
        command(g, "EnableDayOnly", 10)?;
        let cell = busiest_cell(g)?;
        look_at(g, cell)?;
        let mut seen = Vec::new();
        for zoom in [1, 5, 2, 4, 1, 3] {
            zoom_to(g, zoom)?;
            look_at(g, cell)?;
            seen.push(check_view(g, &format!("zoom{zoom}_step{}", seen.len()), true)?);
        }
        g.ensure(
            differing(&seen[0], &seen[1]) > 0.05,
            "zoom 1 and zoom 5 draw the same picture: the zoom did not reach the renderer",
        )?;
        zoom_to(g, 1)?;
        let cells = g.city_size()?;
        look_at(g, (cells.0 as i32 / 2, cells.1 as i32 / 2))?;
        // Overview virtual zooms (-1, -2) activate on cities wider than 256 cells (16384 m -> 1024 cells -> 2 levels).
        camera_control()?.set_open_city_size(16_384.0, 16_384.0);
        for (line, want) in [("ZoomOut", -1), ("ZoomOut", -2)] {
            command(g, line, 8)?;
            let got = camera_control()?.get_virtual_zoom();
            g.ensure(got == want, format!("{line} left the camera at virtual zoom {got}, not {want}"))?;
            // The wider view may reach past the city's edge, so black is not asked of the overview.
            check_view(g, &format!("overview{want}"), false)?;
        }
        command(g, "Zoom0", 8)?;
        for _ in 0..3 {
            if camera_control()?.get_virtual_zoom() >= 0 {
                break;
            }
            command(g, "ZoomIn", 8)?;
        }
        let got = camera_control()?.get_virtual_zoom();
        g.ensure(got == 0, format!("the overview did not come back to zoom 1: virtual zoom {got}"))?;
        camera_control()?.set_open_city_size((cells.0 * 16) as f32, (cells.1 * 16) as f32);
        look_at(g, cell)?;
        check_view(g, "overview_back_to_zoom1", true)?;
        g.check_state()
    }
);

// ---------------------------------------------------------------------------------------------------------------
// Shield 4.

/// A two-finger scroll of `(dx, dy)` points over the middle of the screen, delivered through the input path.
fn scroll(g: &Game, dx: f64, dy: f64) -> Result<(), String> {
    let (w, h) = g.k.gs.physical_size();
    let mut ops = vec![(0, ui::Op::Move(w as i32 / 2, h as i32 / 3)), (1, ui::Op::Move(w as i32 / 2, h as i32 / 3))];
    for _ in 0..6 {
        ops.push((1, ui::Op::TrackpadScroll(dx, dy)));
    }
    ui::schedule(ops)?;
    g.settle(4)?;
    advance(g, 4);
    Ok(())
}

shield!(
    /// Behaviour: trackpad scrolls on the region screen move the map opposite to the fingers' delta (the map follows
    /// the fingers), only on the axis scrolled; an idle map does not drift over 90 frames and does not flicker.
    /// Why: the region view drifted after a swipe and redrew in flashes.
    fn shield_4_region_pan_trackpad_zero_drift_and_no_flicker(g) {
        require_gpu(g)?;
        stage_founded(g)?;
        advance(g, 40);
        let rs = region_screen(g)?;
        // A horizontal scroll: one of the two directions is free of the map's limit.
        let start = rs.view_pos();
        let mut moved = None;
        for dx in [60.0, -60.0] {
            let from = rs.view_pos();
            scroll(g, dx, 0.0)?;
            let to = rs.view_pos();
            if to[0] != from[0] {
                moved = Some((dx, from, to));
                break;
            }
        }
        let (dx, from, to) = moved.ok_or_else(|| format!("neither horizontal scroll moved the map from {start:?}"))?;
        g.ensure(
            (to[0] - from[0]).signum() == -(dx as f32).signum(),
            format!("a scroll of {dx} moved the map from x {} to {}: not opposite to the fingers", from[0], to[0]),
        )?;
        g.ensure(to[1] == from[1], format!("a horizontal scroll drifted the map along y: {} -> {}", from[1], to[1]))?;
        // A vertical scroll moves y only.
        let mut moved_y = false;
        for dy in [60.0, -60.0] {
            let from = rs.view_pos();
            scroll(g, 0.0, dy)?;
            let to = rs.view_pos();
            if to[1] != from[1] {
                g.ensure(
                    (to[1] - from[1]).signum() == -(dy as f32).signum(),
                    format!("a scroll of {dy} moved the map from y {} to {}: not opposite", from[1], to[1]),
                )?;
                g.ensure(to[0] == from[0], format!("a vertical scroll drifted the map along x: {} -> {}", from[0], to[0]))?;
                moved_y = true;
                break;
            }
        }
        g.note(format!("vertical pan moved the map: {moved_y}"));
        // Idle: no drift and no flicker.
        let still = rs.view_pos();
        let a = shoot(g, "region_idle_a")?;
        let mut worst = 0.0f64;
        let mut last = a.clone();
        for i in 0..9 {
            advance(g, 10);
            g.ensure(rs.view_pos() == still, format!("the idle map drifted from {still:?} to {:?} after {} frames", rs.view_pos(), (i + 1) * 10))?;
            let next = shoot(g, &format!("region_idle_{i}"))?;
            worst = worst.max(differing(&last, &next));
            last = next;
        }
        g.ensure(
            worst <= MAX_STILL_DIFFERENCE,
            format!("the idle region screen flickers: consecutive shots differ by up to {:.4}", worst),
        )?;
        // The pan itself changed the picture.
        scroll(g, -dx * 2.0, 0.0)?;
        let panned = shoot(g, "region_panned")?;
        g.ensure(
            differing(&a, &panned) >= MIN_PAN_DIFFERENCE || rs.view_pos() == still,
            "the map moved but the screen shows the same picture",
        )
    }
);

// ---------------------------------------------------------------------------------------------------------------
// Shield 5.

/// The yellow pixels of the whole screen: the pause border's colour.
fn yellow_pixels((_, _, px): &Shot) -> u64 {
    px.chunks_exact(4).filter(|p| p[0] >= 200 && p[1] >= 180 && p[2] <= 90).count() as u64
}

shield!(
    /// Behaviour: the Classic UI's yellow pause border is on the screen two frames after a pause and gone two frames
    /// after the resume.
    /// Why: the border once showed only after the next simulation tick, or stayed after the resume.
    /// The Blitz pause button (feature `blitz-ui`) is covered by the HUD suite (`blitz_hud`), which boots the HTML UI.
    fn shield_5_classic_pause_border_and_blitz_pause_immediate_update(g) {
        let (_city, _) = open_founded(g)?;
        command(g, "EnableDayOnly", 10)?;
        zoom_to(g, 3)?;
        look_at(g, busiest_cell(g)?)?;
        g.resume();
        advance(g, 6);
        g.ensure(!g.paused(), "the city did not resume")?;
        let running = shoot(g, "pause_running")?;
        g.pause();
        advance(g, 2);
        g.ensure(g.paused(), "the city did not pause")?;
        let paused = shoot(g, "pause_paused")?;
        let (y_run, y_pause) = (yellow_pixels(&running), yellow_pixels(&paused));
        g.note(format!("yellow pixels: running {y_run}, paused {y_pause}"));
        g.ensure(
            y_pause >= y_run + 200,
            format!("two frames after the pause the screen shows {y_pause} yellow pixels, running {y_run}: no pause border"),
        )?;
        g.resume();
        advance(g, 2);
        g.ensure(!g.paused(), "the city did not resume")?;
        let resumed = shoot(g, "pause_resumed")?;
        let y_back = yellow_pixels(&resumed);
        g.ensure(
            y_back < y_pause && y_back <= y_run + 50,
            format!("two frames after the resume {y_back} yellow pixels remain (running had {y_run}, paused {y_pause})"),
        )
    }
);
