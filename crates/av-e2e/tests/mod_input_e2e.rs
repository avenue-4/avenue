//! This contract runs only in Avenue: the input and camera hooks of a mod on the real game. A key or a wheel turn a mod
//! consumes (hooks `Key` / `MouseInput`) never reaches the game, and one it passes does; the camera mod's answer to
//! the frame's `CameraInput` moves the city view's camera.
//!
//! The kernel has no OS window and no window thread, so the test plays the binary's two halves itself
//! (`avenue/src/bin/avenue/main.rs`): the game thread runs the binary's own event pump
//! (`avenue::mod_world::install_event_pump`, which asks the mods about each marked group), and the window thread's
//! part is a `WinitInput` on a queue of the test's, whose canvas events go to the game's queue between the begin and
//! end markers `MainThreadInput` puts around one window event while a mod runs. The binary's present tick calls
//! `av_mods::site::frame` once a frame; the kernel does not, so the camera test calls it as that tick does.
//!
//! The mod is a native mod written against the public SDK (`avenue-mod-api`) and linked into a mod host that replaces
//! the booted one, as a restart with that choice would. The original game has no mods, so there is no original to
//! compare with.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use av_e2e::{Game, child};
use av_iface::prelude::ctx;
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
use av_render::camera_control::CameraControlImpl;
use av_render::free_camera::CameraMode as ViewCameraMode;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::winit_input::WinitInput;
use avenue_mod_api::{
    API, CameraCommand, CameraInputEvent, CameraMode, CameraPose, Command, EventAction, Flow, Hook, Hooks, KeyEvent,
    MouseAction, MouseInputEvent, NativeMod, Registrar, SimHost,
};

const ID: &str = "input_probe";
const VERSION: &str = "1.0.0";
const MANIFEST: &str = "id = \"input_probe\"\nname = \"input_probe\"\nversion = \"1.0.0\"\napi = \"1.0\"\n\
                        kind = \"native\"\ncapabilities = [\"input\", \"camera\"]\n[native]\nbuild = \"test\"\n";

/// The key code of the `1` key, the game's farthest zoom key (`cSC4View3DWin::ProcessCommand`: keys 1..5 are
/// Zoom0..4).
const KEY_1: u32 = 0x31;
/// How far the camera mod pans the view per second of frame time, in metres.
const PAN_METRES_PER_SECOND: f32 = 64.0;
/// A point of the city view, in canvas pixels (the kernel's canvas is 1024 x 768; the HUD is at the bottom).
const VIEW_POINT: (i32, i32) = (512, 300);

/// What the mod heard, for the test body (the mod runs on the game thread of the same process).
#[derive(Clone, Debug, PartialEq)]
enum Heard {
    Key { code: u32, pressed: bool },
    Mouse { action: MouseAction, x: f32, y: f32, wheel: f32 },
    Camera { seconds: f32 },
}

static HEARD: Mutex<Vec<Heard>> = Mutex::new(Vec::new());
/// The mod consumes the `1` key and the wheel while this holds, and passes them otherwise.
static CONSUME: AtomicBool = AtomicBool::new(false);
/// The camera mod has turned its orthographic camera on.
static CAMERA_ON: AtomicBool = AtomicBool::new(false);

fn heard() -> MutexGuard<'static, Vec<Heard>> {
    HEARD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the mod heard from index `from` on, frame-held keys and plain moves left out.
fn heard_from(from: usize) -> Vec<Heard> {
    heard()
        .get(from..)
        .map(|all| {
            all.iter().filter(|h| !matches!(h, Heard::Mouse { action: MouseAction::Move, .. })).cloned().collect()
        })
        .unwrap_or_default()
}

/// A probe: takes the `1` key and the wheel while [`CONSUME`] holds; as a camera mod, turns the orthographic camera on
/// at its first frame and then pans it east by [`PAN_METRES_PER_SECOND`] times each frame's time.
#[derive(Default)]
struct Probe;

impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Key);
        r.subscribe(Hook::MouseInput);
        r.subscribe(Hook::CameraInput);
    }
    fn key(&self, _host: &mut dyn SimHost, e: &mut KeyEvent) -> Flow {
        if e.held {
            return Flow::Continue;
        }
        heard().push(Heard::Key { code: e.code, pressed: e.pressed });
        if CONSUME.load(Ordering::Relaxed) && e.code == KEY_1 { Flow::Cancel } else { Flow::Continue }
    }
    fn mouse_input(&self, _host: &mut dyn SimHost, e: &mut MouseInputEvent) -> EventAction {
        heard().push(Heard::Mouse { action: e.action, x: e.x, y: e.y, wheel: e.wheel_delta });
        if CONSUME.load(Ordering::Relaxed) && e.action == MouseAction::Wheel {
            EventAction::Consume
        } else {
            EventAction::Pass
        }
    }
    fn camera_input(&self, host: &mut dyn SimHost, e: &mut CameraInputEvent) {
        heard().push(Heard::Camera { seconds: e.seconds });
        if !CAMERA_ON.swap(true, Ordering::Relaxed) {
            host.command(Command::Camera(CameraCommand::SetMode(CameraMode::Orthographic)));
            return;
        }
        let Some(pose) = host.camera_pose() else { return };
        let [x, y, z] = pose.target;
        let target = [x + e.seconds * PAN_METRES_PER_SECOND, y, z];
        host.command(Command::Camera(CameraCommand::SetPose(CameraPose { target, ..pose })));
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Probe) } }
}

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-mod-input-{}", std::process::id()));
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

/// Points the game at empty mod folders (runs in the child before the boot).
fn prepare_folders() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(paths.mods_dir.parent().expect("a root"));
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
    }
}

/// Replaces the mod host with one started with the probe enabled and trusted.
fn restart_with_probe() -> Result<(), String> {
    let paths = paths();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(ID).expect("id"), true);
    choices.set_trusted(format!("{ID}@{VERSION}"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    session.mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    av_mods::site::install(session);
    Ok(())
}

/// Boots the probe, opens a new city and pauses it.
fn open_city_with_probe(g: &Game) -> Result<(), String> {
    restart_with_probe()?;
    g.ensure(av_mods::site::with_mods(|m| m.is_running(ID)) == Some(true), "the probe mod is not running")?;
    g.ensure(av_mods::site::active(), "no mod session is active")?;
    g.enter_new_city()?;
    g.pause();
    g.frames(5);
    Ok(())
}

/// The window thread's markers (`avenue::mod_world::input`, `Mark::encode`): `MARK | kind | fields` in a private
/// canvas event, the begin marker carrying what the mods see of the window event.
mod marker {
    use av_win::platform::CanvasEvent;

    const MARK: u32 = 0x5C4D_0000;
    const KIND_MOUSE: u32 = 1;
    const KIND_KEY: u32 = 2;
    /// `MouseAction::Move` and `MouseAction::Wheel` in bits 2-3.
    pub const MOVE: u32 = 2;
    pub const WHEEL: u32 = 3;

    fn pair(a: f32, b: f32) -> u64 {
        u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32)
    }

    /// A buttonless mouse event (a move or a wheel turn of `dx` lines) at window point (x, y), no modifier.
    #[allow(clippy::cast_precision_loss)]
    pub fn mouse(action: u32, (x, y): (i32, i32), dx: f32) -> CanvasEvent {
        CanvasEvent::Private {
            code: MARK | KIND_MOUSE | action << 2,
            data1: pair(x as f32, y as f32),
            data2: pair(dx, 0.0),
        }
    }

    /// A key going down or up, not a repeat, no modifier.
    pub fn key(pressed: bool) -> CanvasEvent {
        CanvasEvent::Private { code: MARK | KIND_KEY | u32::from(pressed) << 12, data1: 0, data2: 0 }
    }

    pub fn end() -> CanvasEvent {
        CanvasEvent::Private { code: MARK, data1: 0, data2: 0 }
    }
}

/// The binary's window thread and event pump on the kernel: winit events become the game's canvas events through a
/// `WinitInput`, each wrapped in the markers while a mod runs, and the game thread's pump lets the mods consume them.
struct WindowThread {
    input: WinitInput,
    /// The window thread's own end of a queue: what `input` sends lands here first.
    os: Rc<WinEventQueue>,
    game: Rc<WinEventQueue>,
}

impl WindowThread {
    fn install(g: &Game) -> WindowThread {
        let (os, sender) = WinEventQueue::new();
        os.wait.set(Duration::ZERO);
        let input = WinitInput::new(sender, (av_test::W, av_test::H), 1.0);
        // The game reads its key state from the window thread's input, as the bin wires it.
        g.k.wm.keyboard().set_key_state_source(Some(Rc::new(input.key_state())));
        avenue::view_input_control_city_scroll::set_key_state_source(Some(Rc::new(input.key_state())));
        avenue::mod_world::install_event_pump(&g.k.fw, &g.k.queue);
        WindowThread { input, os, game: g.k.queue.clone() }
    }

    /// One window event: its begin marker while a mod runs (`MainThreadInput::begin`), the canvas events `WinitInput`
    /// makes of it, then the end marker (`MainThreadInput::end`).
    fn event(&mut self, begin: CanvasEvent, translate: impl FnOnce(&mut WinitInput)) {
        let marked = av_mods::site::active();
        if marked {
            self.game.push(begin);
        }
        translate(&mut self.input);
        self.os.pump_os();
        while let Some(ev) = self.os.pop() {
            self.game.push(ev);
        }
        if marked {
            self.game.push(marker::end());
        }
    }

    /// A key pressed and released (`name` as `av_test::ui::key_scancode` knows it), with its text.
    fn key(&mut self, name: &str) {
        let sc = av_test::ui::key_scancode(name).expect("a key name");
        self.event(marker::key(true), |input| input.keyboard_input(sc, true, Some(name)));
        self.event(marker::key(false), |input| input.keyboard_input(sc, false, None));
    }

    fn move_to(&mut self, point: (i32, i32)) {
        self.event(marker::mouse(marker::MOVE, point, 0.0), |input| input.cursor_moved_logical(point.0, point.1));
    }

    /// One wheel notch away from the player at the cursor.
    fn wheel_up(&mut self) {
        let point = self.input.cursor();
        self.event(marker::mouse(marker::WHEEL, point, 1.0), |input| input.mouse_wheel_lines(0.0, 1.0));
    }
}

/// The city view's zoom, 1 (farthest) to 5.
fn zoom() -> Option<i32> {
    avenue::map_data::camera().map(|(_, zoom)| zoom)
}

/// Lets the game run `n` frames and returns the zoom then.
fn zoom_after(g: &Game, n: u32) -> Option<i32> {
    g.frames(n);
    zoom()
}

fn camera_control() -> Option<Rc<CameraControlImpl>> {
    CameraControlImpl::concrete(&ctx().try_renderer()?.get_camera_control()?)
}

/// Behaviour: while the probe mod passes keys, the `3` key reaches the game (the view zooms to 3) and the mod heard
/// it go down and up (code 0x33); while it consumes the `1` key, pressing `1` leaves the zoom at 3, and the mod heard
/// both the press and the release; let go, the same `1` key zooms the view out to 1.
/// Why: port-only; a camera mod taking WASD or a shortcut must keep the game from also acting on the key, and every
/// key it does not take must reach the game unchanged (`avenue::mod_world::input`).
#[test]
fn a_key_the_mod_consumes_never_reaches_the_game_and_a_passed_key_does() {
    child::before_boot(prepare_folders);
    child::run(
        concat!(module_path!(), "::a_key_the_mod_consumes_never_reaches_the_game_and_a_passed_key_does"),
        |g: &mut Game| -> Result<(), String> {
            open_city_with_probe(g)?;
            let mut os = WindowThread::install(g);

            let start = heard().len();
            os.key("3");
            g.ensure(zoom_after(g, 5) == Some(3), format!("the passed 3 key left the zoom at {:?}", zoom()))?;
            let three = heard_from(start);
            g.ensure(
                three == [Heard::Key { code: 0x33, pressed: true }, Heard::Key { code: 0x33, pressed: false }],
                format!("for the 3 key the mod heard {three:?}"),
            )?;

            CONSUME.store(true, Ordering::Relaxed);
            let start = heard().len();
            os.key("1");
            g.ensure(zoom_after(g, 10) == Some(3), format!("the consumed 1 key moved the zoom to {:?}", zoom()))?;
            let one = heard_from(start);
            g.ensure(
                one == [Heard::Key { code: KEY_1, pressed: true }, Heard::Key { code: KEY_1, pressed: false }],
                format!("for the consumed 1 key the mod heard {one:?}"),
            )?;

            CONSUME.store(false, Ordering::Relaxed);
            os.key("1");
            g.ensure(zoom_after(g, 5) == Some(1), format!("the passed 1 key left the zoom at {:?}", zoom()))?;
            g.check_state()
        },
    );
}

/// Behaviour: with the cursor over the city view at zoom 3, a wheel notch the probe mod consumes leaves the zoom at
/// 3, and the mod heard the turn (one notch, at the cursor's point); let go, the same notch zooms the view in to 4.
/// Why: port-only; a camera mod taking the wheel must keep the game's own wheel zoom from also running, and a wheel
/// it does not take must reach the game (`avenue::mod_world::input`).
#[test]
fn a_wheel_turn_the_mod_consumes_never_zooms_the_view_and_a_passed_one_does() {
    child::before_boot(prepare_folders);
    child::run(
        concat!(module_path!(), "::a_wheel_turn_the_mod_consumes_never_zooms_the_view_and_a_passed_one_does"),
        |g: &mut Game| -> Result<(), String> {
            open_city_with_probe(g)?;
            let mut os = WindowThread::install(g);
            os.key("3");
            g.ensure(zoom_after(g, 5) == Some(3), format!("the 3 key left the zoom at {:?}", zoom()))?;
            os.move_to(VIEW_POINT);
            g.frames(2);

            CONSUME.store(true, Ordering::Relaxed);
            let start = heard().len();
            os.wheel_up();
            g.ensure(zoom_after(g, 10) == Some(3), format!("the consumed wheel moved the zoom to {:?}", zoom()))?;
            #[allow(clippy::cast_precision_loss)]
            let (x, y) = (VIEW_POINT.0 as f32, VIEW_POINT.1 as f32);
            let turn = heard_from(start);
            g.ensure(
                turn == [Heard::Mouse { action: MouseAction::Wheel, x, y, wheel: 1.0 }],
                format!("for the consumed wheel the mod heard {turn:?}"),
            )?;

            CONSUME.store(false, Ordering::Relaxed);
            os.wheel_up();
            g.ensure(zoom_after(g, 10) == Some(4), format!("the passed wheel left the zoom at {:?}", zoom()))?;
            g.check_state()
        },
    );
}

/// Behaviour: the kernel's own frames never raise `CameraInput` (the view stays on the game's camera); the frame the
/// binary's present tick runs (`av_mods::site::frame`) hands the camera mod the frame's time, and its answers reach
/// the city view's camera: the first turns the orthographic camera on where the view stood, the next (0.25 s) pans
/// the view's target 16 m east and nothing else, and the game keeps it there over the next frames.
/// Why: port-only; a camera mod drives the view from its frame hook, also while the city is paused.
#[test]
fn the_camera_mods_frame_answer_moves_the_city_views_camera() {
    child::before_boot(prepare_folders);
    child::run(
        concat!(module_path!(), "::the_camera_mods_frame_answer_moves_the_city_views_camera"),
        |g: &mut Game| -> Result<(), String> {
            open_city_with_probe(g)?;
            let cc = camera_control().ok_or("no camera control on the city view")?;
            g.frames(5);
            g.ensure(cc.camera_mode() == ViewCameraMode::Classic, "the kernel's frames turned a mod camera on")?;
            g.ensure(heard_from(0).is_empty(), format!("the kernel's frames reached the mod: {:?}", heard_from(0)))?;
            let [x0, y0, z0] = cc.view_target_position.get();

            av_mods::site::frame(0.0);
            g.ensure(
                cc.camera_mode() == ViewCameraMode::Orthographic,
                format!("the mod's first answer left the camera {:?}", cc.camera_mode()),
            )?;
            let seeded = cc.view_target_position.get();
            g.ensure(
                seeded == [x0, y0, z0],
                format!("the switch moved the target from {:?} to {seeded:?}", [x0, y0, z0]),
            )?;

            av_mods::site::frame(0.25);
            let want = [x0 + 0.25 * PAN_METRES_PER_SECOND, y0, z0];
            let panned = cc.view_target_position.get();
            let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
            g.ensure(near(panned, want), format!("after a 0.25 s frame the target is {panned:?}, not {want:?}"))?;
            let frames = heard_from(0);
            g.ensure(
                frames == [Heard::Camera { seconds: 0.0 }, Heard::Camera { seconds: 0.25 }],
                format!("the mod heard {frames:?}"),
            )?;

            g.frames(5);
            let kept = cc.view_target_position.get();
            g.ensure(near(kept, want), format!("the game moved the panned target to {kept:?}"))?;
            g.check_state()
        },
    );
}
