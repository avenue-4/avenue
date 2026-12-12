//! The city view drawn with the retained static scenes against the same view drawn live, pixel by pixel, on the real
//! GPU and the front end's driver (`SC4TEST_GPU=1 SC4TEST_FRONT_DRIVER=1`, on the real clock `SC4TEST_WALLCLOCK=1`,
//! which [`prepare`] sets), on the retail-made `E2E-Big-City-10y.sc4` fixture.
//!
//! The scenario changes the city (bulldozes a block, lays a street across it, zones beside it, bulldozes again at a
//! far zoom, lays a street at a close zoom) and moves the camera (pans, zooms out and in, rotates). After every step it
//! compares the frame the player sees with the same view drawn with the scene cache off
//! (`render_3d::set_port_scene_cache_enabled(false)`, the switch `AVENUE_SCENE_CACHE=0` sets): a scene captured before
//! a change and replayed after it shows a different picture. Compared: the first frame after a camera step (unless a
//! resident zoom scene is shown while the grid catches up), and the settled frame after every step, once the zoom's
//! background loader is done. The simulation is paused, the day held, the animation ticks stopped (but while the
//! loader catches up: it runs on them) and the dynamic view off, so nothing else changes between the two draws. A
//! pixel differs when it is past [`NOISE_LEVEL`] from every pixel at or next to it in the other picture; a frame fails
//! past [`MAX_NOISE_PIXELS`] such pixels of the 3D band.
//!
//! It also prints the static draw time of every frame (`render_3d::port_take_static_draws`).
//!
//! Without game data it skips like every av-e2e test; without a GPU it fails. Run:
//! `cargo test --release -p av-e2e --test retained_scene_parity -- --nocapture`.

use std::rc::Rc;

use av_e2e::read::Area;
use av_e2e::{Game, child};
use av_render::render_3d::{
    Render3D, port_live_render, port_record_static_draws, port_take_static_draws, set_port_scene_cache_enabled,
};

/// The founded city: the 10-year big-city fixture, staged under the regional record's name.
const REGION: &str = "Timbuktu";
const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";
/// The longest a zoom's background swap may take before its settled frame is compared.
const SWAP_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// A replay relights a scene captured earlier: an unchanged city replayed differs from its live draw by up to a few
/// levels on about 0.1% of the pixels, and by more on a handful of isolated pixels of thin poles (measured on this
/// city: at most 7 pixels past [`NOISE_LEVEL`] over every step). A pixel counts as different past this level on
/// any channel ...
const NOISE_LEVEL: u8 = 32;
/// ... and a frame fails past this many such pixels. A street, a zone or a bulldozed lot changes hundreds.
const MAX_NOISE_PIXELS: u64 = 24;

/// The temporary folder of this run.
fn root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("av-e2e-scene-parity-{}", std::process::id()))
}

/// Runs in the child before the boot: an empty mod folder of the run's own, the real clock, the real GPU and the
/// front driver.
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

macro_rules! gpu_test {
    ($(#[$m:meta])* fn $name:ident($g:ident) $body:block) => {
        #[test]
        $(#[$m])*
        fn $name() {
            child::before_boot(prepare);
            child::run(concat!(module_path!(), "::", stringify!($name)), |$g: &mut Game| -> Result<(), String> { $body });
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

/// Runs a console command (no frame).
fn exec(g: &Game, line: &str) -> Result<(), String> {
    let r = g.k.exec(line);
    g.ensure(r.status == 0, format!("{line}: status {}", r.status))
}

fn render() -> Result<Rc<Render3D>, String> {
    port_live_render().ok_or_else(|| "no live city renderer".to_string())
}

/// Stops (or restarts) the city view's animation ticks: the dynamic view (automata, animated props) then draws the
/// same picture every frame.
fn freeze_animation(on: bool) -> Result<(), String> {
    let view = av_iface::prelude::ctx().try_view3d().ok_or("no city view")?;
    let view = avenue::view3_d_win::View3DWin::concrete(&view).ok_or("not the engine's city view")?;
    view.o2a.no_animation_tick.set(on);
    Ok(())
}

type Shot = (u32, u32, Vec<u8>);

fn screen(g: &Game) -> Shot {
    let (w, h) = g.k.gs.physical_size();
    (w, h, g.k.gs.screen_rgba())
}

/// The pixels of the 3D band (rows and columns the panels and the bottom bar never cover) that differ past
/// [`NOISE_LEVEL`] from every pixel at or next to them in the other ([`near`]), and the bounding box of them.
fn differing((w, h, a): &Shot, (_, _, b): &Shot) -> (u64, [usize; 4]) {
    let (w, h) = (*w as usize, *h as usize);
    let (mut n, mut bb) = (0u64, [usize::MAX, usize::MAX, 0, 0]);
    for y in h / 10..h * 6 / 10 {
        for x in w / 20..w * 19 / 20 {
            if !near(a, b, w, x, y) || !near(b, a, w, x, y) {
                n += 1;
                bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x), bb[3].max(y)];
            }
        }
    }
    (n, bb)
}

/// Whether pixel `(x, y)` of `a` matches (within [`NOISE_LEVEL`] on every channel) one of `b`'s pixels at or next
/// to it: a thin line (a power cable) rasterised one pixel off in a replay is not a different picture, a building,
/// lot or street there or not is.
fn near(a: &[u8], b: &[u8], w: usize, x: usize, y: usize) -> bool {
    let i = (y * w + x) * 4;
    (y - 1..=y + 1).any(|yy| {
        (x - 1..=x + 1).any(|xx| {
            let j = (yy * w + xx) * 4;
            (0..3).all(|c| a[i + c].abs_diff(b[j + c]) <= NOISE_LEVEL)
        })
    })
}

fn save(g: &Game, name: &str, shot: &Shot) -> Result<(), String> {
    let p = g.out().join(format!("{name}.png"));
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    av_test::lua::write_png(&p, shot.0, shot.1, &shot.2)
}

/// The scenario's record: every comparison, and the static draw times.
#[derive(Default)]
struct Record {
    failures: Vec<String>,
    lines: Vec<String>,
}

impl Record {
    /// The view drawn with the scene cache off, after the zoom's background swap (if any) has ended.
    fn live(g: &Game) -> Result<Shot, String> {
        set_port_scene_cache_enabled(false);
        render()?.port_redraw_whole_view();
        advance(g, 1);
        let shot = screen(g);
        set_port_scene_cache_enabled(true);
        render()?.port_redraw_whole_view();
        Ok(shot)
    }

    /// The frame drawn now, while the camera moves, against the live draw of the same view.
    fn moving_frame(&mut self, g: &Game, name: &str) -> Result<(), String> {
        let shot = screen(g);
        if swap_pending()? {
            return Ok(());
        }
        let live = Self::live(g)?;
        port_take_static_draws();
        self.compare(g, name, &shot, &live)
    }

    /// Compares `shot` (drawn with the cache) with the live draw `live`.
    fn compare(&mut self, g: &Game, name: &str, shot: &Shot, live: &Shot) -> Result<(), String> {
        let (n, bb) = differing(shot, live);
        // `SCENE_PARITY_SAVE_ALL=1` keeps every compared pair, not only the differing ones.
        if std::env::var_os("SCENE_PARITY_SAVE_ALL").is_some() {
            save(g, &format!("all/{name}_cache"), shot)?;
            save(g, &format!("all/{name}_live"), live)?;
        }
        if n <= MAX_NOISE_PIXELS {
            self.lines.push(format!("{name}: same ({n} isolated pixels past the noise level)"));
            return Ok(());
        }
        save(g, &format!("{name}_cache"), shot)?;
        save(g, &format!("{name}_live"), live)?;
        let msg = format!("{name}: {n} pixels differ from the live draw, within {bb:?}");
        self.lines.push(msg.clone());
        self.failures.push(msg);
        Ok(())
    }

    /// After a step: the first frame the player sees, against the live draw of the same moment, unless the view
    /// shows a resident zoom scene its grid is still catching up with (a pending swap: the scene, unchanged since its
    /// capture, is complete where the grid is not yet); then the settled frame once any swap has ended, against the
    /// live draw then. Records the static draw times of the step's frames.
    /// A step that changes the city (`camera` false) has its first frame left out: the tool may go on changing the
    /// city on the next frames (a street's pieces, the lots it takes), so the live draw of a later frame is not that
    /// frame's picture; the camera steps that follow it show the change through the scenes.
    fn step(&mut self, g: &Game, name: &str, camera: bool) -> Result<(), String> {
        port_take_static_draws();
        advance(g, 1);
        let first = screen(g);
        let first_ms = port_take_static_draws();
        let swapping = swap_pending()?;
        if !camera {
            // The third frame after the change, when the tool is done with it: the still view shows the change.
            advance(g, 2);
            let third = screen(g);
            let live = Self::live(g)?;
            port_take_static_draws();
            self.compare(g, &format!("{name}_third"), &third, &live)?;
            advance(g, 8);
        } else if !swapping {
            let live = Self::live(g)?;
            port_take_static_draws();
            self.compare(g, &format!("{name}_first"), &first, &live)?;
        }
        let mut swap_frames = 0;
        // The background loader runs on the animation tick: it ticks while the loader catches up.
        let start = std::time::Instant::now();
        if swap_pending()? || loader_busy() {
            freeze_animation(false)?;
            while (swap_pending()? || loader_busy()) && start.elapsed() < SWAP_WAIT {
                advance(g, 1);
                swap_frames += 1;
            }
            freeze_animation(true)?;
        }
        // The loader's off-screen tail of a large city outlasts the wait here. A resident scene of this view shown
        // then is complete where the grid is not (the live draw lacks the tail's models): it must be unchanged since
        // its capture, and the pixel comparison waits for the next step. A proxy swap still pending is ended for the
        // renderer, and both draws below come from the same grid.
        let resident = {
            let r = render()?;
            r.port_static_slot(r.port_static_slot_key_now())
        };
        if let Some(st) = resident.filter(|_| loader_busy())
            && swap_pending()?
        {
            if st.edit_dirty || st.parts_changed != 0 {
                let msg = format!("{name}: a scene changed since its capture is shown during the zoom swap");
                self.failures.push(msg.clone());
                self.lines.push(msg);
            } else {
                self.lines.push(format!(
                    "{name}: resident scene shown while the loader's tail loads: unchanged since capture"
                ));
            }
            port_take_static_draws();
            return Ok(());
        }
        let forced = swap_pending()?;
        if forced {
            end_swap()?;
        }
        let swap_ms = port_take_static_draws();
        // The view redrawn whole with the cache (what a camera move at this place shows), then settled.
        render()?.port_redraw_whole_view();
        advance(g, 2);
        let settled = screen(g);
        let settled_ms = port_take_static_draws();
        let live = Self::live(g)?;
        let live_ms = port_take_static_draws();
        let fmt = |v: &[f64]| v.iter().map(|ms| format!("{ms:.1}")).collect::<Vec<_>>().join(" ");
        self.lines.push(format!(
            "{name}: static draw ms first [{}]{} swap({swap_frames} frames{}) [{}] settled [{}] live [{}]",
            fmt(&first_ms),
            if swapping { " (resident swap)" } else { "" },
            if forced { ", ended by the test" } else { "" },
            fmt(&swap_ms),
            fmt(&settled_ms),
            fmt(&live_ms)
        ));
        self.compare(g, &format!("{name}_settled"), &settled, &live)
    }
}

/// Whether the current view's zoom swap is pending (its resident scene or a proxy shown while the grid catches up).
fn swap_pending() -> Result<bool, String> {
    let r = render()?;
    let key = r.port_static_slot_key_now();
    Ok(r.port_static_slot(key).is_some_and(|s| s.swap_pending) || r.st.borrow().port_proxy_swap.is_some())
}

/// Whether the background loader still has cells to load or commit (the grid is not complete yet).
fn loader_busy() -> bool {
    av_render::model_background_loader::port_live_loader().is_some_and(|l| {
        let l = l.borrow();
        !l.tasks.is_empty() || !l.loaded_cells.is_empty() || !l.port_deferred_offscreen_cells.is_empty()
    })
}

/// Ends the current view's pending zoom swap for the renderer, as the loader does once its cells are in.
fn end_swap() -> Result<(), String> {
    let r = render()?;
    let key = r.port_static_slot_key_now();
    let (zoom, rotation) = (((key >> 8) & 0xff) as i32, (key & 0xff) as i32);
    if r.st.borrow().port_proxy_swap.is_some() {
        r.port_end_proxy_zoom_swap(zoom, rotation);
    }
    if r.port_static_slot(key).is_some_and(|s| s.swap_pending) {
        r.port_end_zoom_swap(zoom, rotation);
    }
    Ok(())
}

/// Turns the dynamic view (automata, zots, animated props, all drawn live every frame whatever the scene cache) off
/// or on: the comparison is about the static view the scenes hold.
fn dynamic_view(on: bool) {
    av_iface::prelude::ctx().render_properties().set_bool_value(1, on);
}

/// The cell of the view with the most lots around it among a grid over the city.
fn busiest_cell(g: &Game) -> Result<(i32, i32), String> {
    let cells = g.city_size()?;
    let mut best = ((cells.0 / 2) as i32, (cells.1 / 2) as i32);
    let mut most = 0;
    for z in (48..cells.1 as i32 - 48).step_by(48) {
        for x in (48..cells.0 as i32 - 48).step_by(48) {
            let n = g.lots(Area::new(x - 12, z - 12, x + 12, z + 12))?.len();
            if n > most {
                most = n;
                best = (x, z);
            }
        }
    }
    Ok(best)
}

gpu_test!(
    /// Behaviour: after every city change (bulldozing, a street, zoning) and every camera move (pan, zoom out and in,
    /// rotation), the frame drawn with the retained scenes is the frame drawn live, pixel for pixel, on the first
    /// frame and once settled.
    /// Why: a scene captured before a change was replayed after it: streets vanished on a pan or a zoom and a
    /// bulldozed building came back, then each blinked to the right picture once the view settled.
    fn the_city_view_with_retained_scenes_is_the_live_view_after_every_change_and_move(g) {
        g.ensure(av_test::front_driver().is_some(), "no front driver: needs SC4TEST_GPU=1 and SC4TEST_FRONT_DRIVER=1")?;
        g.load_city_fixture(REGION, FIXTURE, FILE, CITY)?;
        g.pause();
        exec(g, "EnableDayOnly")?;
        advance(g, 30);
        freeze_animation(true)?;
        dynamic_view(false);
        port_record_static_draws(true);
        let (cx, cz) = busiest_cell(g)?;
        let mut rec = Record::default();
        let pan = |x: i32, z: i32| format!("SetViewTarget \"cell\" {x} {z}");
        let demolish = |x: i32, z: i32, r: i32| format!("Demolish {} {} {} {} \"None\"", x - r, z - r, x + r, z + r);
        // A step is one or more commands, two frames apart; "a | b" changes the city and moves the camera right after,
        // before any refresh of the scenes could catch up.
        let steps: Vec<(&str, String)> = vec![
            ("look", pan(cx, cz)),
            ("zoom3", "Zoom2".into()),
            ("bulldoze_block", demolish(cx, cz, 6)),
            ("pan_after_bulldoze", pan(cx + 3, cz)),
            ("street", format!("PlaceNetwork Street {} {cz} {} {cz} false", cx - 6, cx + 6)),
            ("pan_after_street", pan(cx - 3, cz)),
            ("zone", format!("PlaceZone 1 {} {} {} {}", cx - 5, cz + 1, cx + 5, cz + 3)),
            ("pan_after_zone", pan(cx, cz + 3)),
            ("bulldoze_then_pan", format!("{} | {}", demolish(cx - 10, cz + 4, 3), pan(cx - 6, cz + 4))),
            (
                "bulldoze_then_scroll",
                format!(
                    "{} | {} | {} | {} | {}",
                    demolish(cx + 2, cz + 9, 3),
                    pan(cx, cz + 6),
                    pan(cx + 1, cz + 6),
                    pan(cx + 2, cz + 6),
                    pan(cx + 3, cz + 6)
                ),
            ),
            ("street_then_pan", format!("PlaceNetwork Street {} {} {} {} false | {}", cx - 14, cz - 3, cx - 6, cz - 3, pan(cx - 8, cz))),
            ("pan_east", pan(cx + 12, cz)),
            ("pan_back", pan(cx, cz)),
            ("bulldoze_then_zoom_out", format!("{} | Zoom0", demolish(cx + 4, cz - 10, 3))),
            ("pan_far", pan(cx + 24, cz + 24)),
            ("pan_far_back", pan(cx, cz)),
            ("bulldoze_far", demolish(cx + 11, cz, 4)),
            ("pan_after_bulldoze_far", pan(cx + 8, cz)),
            ("bulldoze_then_pan_far", format!("{} | {}", demolish(cx - 4, cz + 14, 4), pan(cx - 12, cz + 12))),
            (
                "bulldoze_then_scroll_far",
                format!(
                    "{} | {} | {} | {}",
                    demolish(cx + 20, cz - 4, 4),
                    pan(cx - 10, cz + 12),
                    pan(cx - 8, cz + 12),
                    pan(cx - 6, cz + 12)
                ),
            ),
            ("bulldoze_then_rotate", format!("{} | RotateCW", demolish(cx + 14, cz + 14, 4))),
            ("bulldoze_then_zoom_in", format!("{} | Zoom3", demolish(cx - 14, cz - 14, 4))),
            ("street_close", format!("PlaceNetwork Street {cx} {} {cx} {} false", cz - 6, cz + 6)),
            ("pan_after_street_close", pan(cx + 2, cz + 2)),
            ("zoom_out_2", "Zoom1".into()),
            ("bulldoze_then_rotate_back", format!("{} | RotateCCW", demolish(cx + 6, cz + 20, 3))),
            ("zoom_out_1_again", "Zoom0".into()),
            // Time passes: the city grows and the sun moves; then the other zooms' scenes come back.
            ("day_and_night", "EnableDayAndNight".into()),
            ("time_passes", "RUN 1500".into()),
            ("zoom_in_after_dusk", "Zoom2".into()),
            ("more_time_passes", "RUN 1500".into()),
            ("zoom_in_after_time", "Zoom2".into()),
            ("zoom_out_after_time", "Zoom0".into()),
        ];
        for (name, step) in &steps {
            let lines: Vec<&str> = step.split(" | ").collect();
            for (n, line) in lines.iter().enumerate() {
                if n > 0 {
                    // The camera moves on the next frame: each moving frame is compared.
                    advance(g, 1);
                    if n > 1 {
                        rec.moving_frame(g, &format!("{name}_{n}"))?;
                    }
                }
                if let Some(frames) = line.strip_prefix("RUN ") {
                    // The simulation runs (the city grows, the day goes on), then pauses again.
                    let frames: u32 = frames.parse().map_err(|_| format!("{line}: frames"))?;
                    freeze_animation(false)?;
                    g.resume();
                    advance(g, frames);
                    g.pause();
                    freeze_animation(true)?;
                } else {
                    exec(g, line)?;
                }
            }
            let last = lines.last().copied().unwrap_or_default();
            let camera = !last.starts_with("Demolish") && !last.starts_with("Place") && !last.starts_with("RUN ");
            rec.step(g, name, camera)?;
        }
        dynamic_view(true);
        let report = rec.lines.join("\n");
        std::fs::create_dir_all(g.out()).map_err(|e| e.to_string())?;
        std::fs::write(g.out().join("report.txt"), &report).map_err(|e| e.to_string())?;
        eprintln!("retained scene parity:\n{report}");
        g.ensure(rec.failures.is_empty(), format!("frames differ from the live draw:\n{}", rec.failures.join("\n")))
    }
);
