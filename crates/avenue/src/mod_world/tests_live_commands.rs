//! The live-play and presentation commands of a running mod, read back where the game keeps their effect: a native
//! probe mod (live play, not deterministic) sends each command from its `Month` call on a real `Mods` runtime
//! installed at the game's sites with [`CityWorld`]; the runtime routes it and hands it to the host
//! (`CityWorld::apply_command`, then the frame's [`super::deferred_requests`] for the queued ones), and the test reads
//! the game object the command changes: the city view's camera control and tool stack, the cursor capture the window
//! takes, the simulator's pause, speed, clock and date, and the mods' windows on screen.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use av_city::twenty_four_hour_clock::TwentyFourHourClock;
use av_iface::prelude::ctx;
use av_iface::{
    CityInterface, FakeCityInterface, SimulatorInterface, TerrainInterface, TwentyFourHourClockInterface,
    View3DWinInterface, ui_api::WinCalloutBoxInterface,
};
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline, site};
use av_render::camera_control::CameraControlImpl;
use av_terrain::ground_paint::{GroundPaintLayer, layer_stats};
use av_terrain::terrain::{TVertex, Terrain};
use av_ui::simulator::{SERVICE_SIMULATOR, Simulator};
use av_view::view3_d_win::{CameraZoom, View3DWin};
use avenue_mod_api::ui::{PanelSpec, TabSpec, UiWidget};
use avenue_mod_api::{
    API, CameraCommand, CameraLimits, CameraMode, CameraPose, CellXZ, Command, Date, EnvCommand, GridOverlay,
    GroundCommand, GroundShape, GroundVertex, Hook, Hooks, MonthEvent, NativeMod, OverlayCommand, Registrar,
    SettingValue, SimHost, ToolCommand, ToolRef, UiActionEvent, UiCommand, UvMap,
};
use framework::date::JulianDate;
use framework::message2::MessageServer2;

use crate::mod_world::CityWorld;

const PROBE: &str = "id = \"live-probe\"\nname = \"Live probe\"\nversion = \"0.1.0\"\napi = \"1.1\"\n\
                     kind = \"native\"\ncapabilities = [\"camera\", \"ui\", \"world-write\", \"cheats\", \"terrain\"]\n\
                     [native]\nbuild = \"test\"\n";

thread_local! {
    /// The commands the probe sends at its next `Month` call.
    static PENDING: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
    /// The ids of the `UiAction`s the probe was handed, in order.
    static ACTIONS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// On every month: sends the pending commands, in order. Keeps the id of every `UiAction` it is handed.
struct LiveProbe;

impl Hooks for LiveProbe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::UiAction);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        for command in PENDING.with(|pending| std::mem::take(&mut *pending.borrow_mut())) {
            host.command(command);
        }
    }

    fn ui_action(&self, _host: &mut dyn SimHost, e: &mut UiActionEvent) {
        ACTIONS.with(|actions| actions.borrow_mut().push(e.id.clone()));
    }
}

fn probe() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(LiveProbe) } }
}

/// The probe declared by `manifest` (id `live-probe`, version 0.1.0), enabled and trusted in folders under `dir`,
/// loaded for live play.
fn boot_with(dir: &Path, manifest: &'static str) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("live-probe").expect("a valid id"), true);
    choices.set_trusted("live-probe@0.1.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest, entry: probe }],
        build: "test".to_owned(),
        timing: Timing::Play,
        spawn: run_inline(),
    })
}

/// The mod sites and decision sites of this process, held for one test, on a live (not deterministic) thread, with
/// the probe running. Dropping it takes the session, the city view and the city away.
struct Stage {
    _live: framework::clock::ThreadDeterministic,
    _decide: std::sync::MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
}

impl Stage {
    fn new() -> Self {
        Self::with(PROBE, |_| {})
    }

    /// [`Stage::new`] with the probe declared by `manifest`; `prepare` writes into the mods folder before the load.
    fn with(manifest: &'static str, prepare: impl FnOnce(&Path)) -> Self {
        let decide = crate::mod_boot::decide_turn();
        let live = framework::clock::deterministic_on_this_thread(false);
        let dir = tempfile::tempdir().expect("a temp folder");
        prepare(&dir.path().join("mods"));
        let mods = boot_with(dir.path(), manifest);
        assert!(mods.has_running(), "the probe runs: {:?}", mods.log_lines("live-probe"));
        site::install(site::Session { mods, world: Box::new(CityWorld) });
        Stage { _live: live, _decide: decide, _dir: dir }
    }

    /// The probe's log: a refused command is logged there.
    fn log(&self) -> Vec<String> {
        site::with_mods(|mods| mods.log_lines("live-probe").iter().map(|line| (*line).to_owned()).collect())
            .unwrap_or_default()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        site::uninstall();
        super::domain::discard_city_commands();
        ctx().set_view3d(None);
        ctx().set_city(None);
        ctx().set_terrain(None);
        ctx().remove_service(SERVICE_SIMULATOR);
    }
}

/// The probe sends `commands` at the next month; then the host's frame step carries out what was queued for it.
fn send(commands: Vec<Command>) {
    PENDING.with(|pending| *pending.borrow_mut() = commands);
    site::with_session(|mods, world, out| mods.month(world, &mut MonthEvent { date: Date::default() }, out))
        .expect("a session is installed");
    super::deferred_requests();
}

/// The open city of these tests: the game's own simulator and 24-hour clock behind the city interface.
struct Town {
    simulator: Rc<Simulator>,
    clock: Rc<TwentyFourHourClock>,
    terrain: Rc<Terrain>,
}

impl framework::Object for Town {}

impl FakeCityInterface for Town {
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        Some(self.simulator.clone())
    }
    fn get24_hour_clock(&self) -> Option<Rc<dyn TwentyFourHourClockInterface>> {
        Some(self.clock.clone())
    }
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        Some(self.terrain.clone())
    }
}

/// The side of the test city, in cells.
const CITY_CELLS: i32 = 16;

/// The game's terrain of a flat city of [`CITY_CELLS`] a side, at an altitude of 10 m.
fn flat_terrain() -> Rc<Terrain> {
    let (vx, vz) = (CITY_CELLS + 1, CITY_CELLS + 1);
    let terrain = Terrain::new_rc();
    terrain.cell_count_x.set(CITY_CELLS);
    terrain.cell_count_z.set(CITY_CELLS);
    terrain.vert_count_x.set(vx.cast_unsigned());
    terrain.vert_count_z.set(vz.cast_unsigned());
    terrain.vertex_count.set((vx * vz).cast_unsigned());
    terrain.neighbor_offsets.set([-1, !vx, -vx, 1 - vx, 1, vx + 1, vx, vx - 1]);
    let count = usize::try_from(vx * vz).expect("a small city");
    *terrain.vertices.borrow_mut() = vec![TVertex { altitude: 10.0, ..Default::default() }; count];
    terrain
}

/// A city opened as this thread's city, with its simulator registered as the game's simulator service.
fn open_city() -> Rc<Town> {
    let simulator = Simulator::new();
    simulator.set_message_server(Some(MessageServer2::new()));
    let terrain = flat_terrain();
    let town =
        Rc::new(Town { simulator: simulator.clone(), clock: TwentyFourHourClock::new(), terrain: terrain.clone() });
    ctx().set_terrain(Some(terrain as Rc<dyn TerrainInterface>));
    ctx().remove_service(SERVICE_SIMULATOR);
    ctx().add_service(SERVICE_SIMULATOR, simulator as Rc<dyn framework::Object>);
    ctx().set_city(Some(town.clone() as Rc<dyn CityInterface>));
    town
}

/// A city view (the game's own window object, not shown) with a camera control, as the open city's view.
fn open_city_view() -> (Rc<View3DWin>, Rc<CameraControlImpl>) {
    let view = View3DWin::new_members();
    let camera = CameraControlImpl::new();
    view.camera.replace(Some(camera.clone() as Rc<dyn CameraZoom>));
    // The tool's cursor text goes to the view's cursor callout, made when the view's window is built.
    let callout: Rc<dyn WinCalloutBoxInterface> = av_advisors::win_callout_box::WinCalloutBox::new();
    view.cursor_callout.replace(Some(callout));
    ctx().set_view3d(Some(view.clone() as Rc<dyn View3DWinInterface>));
    (view, camera)
}

fn pose(target: [f32; 3], distance: f32, yaw: f32, pitch: f32) -> CameraPose {
    CameraPose { target, distance, yaw, pitch, roll: 0.0, ..CameraPose::DEFAULT }
}

/// The free camera's pose as (target, distance, yaw, pitch), rounded to a thousandth.
fn free_pose(camera: &CameraControlImpl) -> ([f32; 3], f32, f32, f32) {
    let round = |v: f32| (v * 1000.0).round() / 1000.0;
    let p = camera.free_pose();
    (p.target.map(round), round(p.distance), round(p.yaw), round(p.pitch))
}

/// Behaviour: a mod's `SetPose` moves the city view's free camera to the pose; its `SetLimits` become the camera's
/// limits, so a later pose past them is held at the limit; its `AnimateTo` starts an animation to the pose that
/// reaches it once its seconds have run.
/// Why: the camera commands are a mod's way to drive the view; each must reach the camera control the city view
/// draws from, not only the runtime's copy.
#[test]
fn a_mods_camera_commands_move_the_city_views_camera() {
    let stage = Stage::new();
    let (_view, camera) = open_city_view();
    send(vec![Command::Camera(CameraCommand::SetMode(CameraMode::Free))]);
    assert!(camera.free_camera_active(), "the free camera: {:?}", stage.log());

    send(vec![Command::Camera(CameraCommand::SetPose(pose([100.0, 20.0, 200.0], 300.0, 1.0, 0.6)))]);
    assert_eq!(free_pose(&camera), ([100.0, 20.0, 200.0], 300.0, 1.0, 0.6), "the pose: {:?}", stage.log());

    let limits =
        CameraLimits { pitch_min_deg: 20.0, pitch_max_deg: 50.0, dist_min: 50.0, dist_max: 250.0, target_bounds: None };
    send(vec![Command::Camera(CameraCommand::SetLimits(limits))]);
    let held = camera.free_camera_state().limits();
    assert_eq!((held.pitch_min_deg, held.pitch_max_deg, held.dist_min, held.dist_max), (20.0, 50.0, 50.0, 250.0));
    send(vec![Command::Camera(CameraCommand::SetPose(pose([0.0; 3], 900.0, 0.5, 1.4)))]);
    assert_eq!(free_pose(&camera).1, 250.0, "the distance is held at the mod's limit");
    assert_eq!(free_pose(&camera).3, (50f32.to_radians() * 1000.0).round() / 1000.0, "and the pitch");

    let to = pose([40.0, 0.0, 60.0], 120.0, 2.0, 0.5);
    send(vec![Command::Camera(CameraCommand::AnimateTo { pose: to, seconds: 2.0 })]);
    let animation = camera.free_camera_state().animation().cloned().expect("an animation runs");
    assert_eq!(animation.seconds, 2.0);
    assert_ne!(free_pose(&camera), ([40.0, 0.0, 60.0], 120.0, 2.0, 0.5), "not there at once");
    // The frame advances the free camera by the time drawn (`free_camera_frame`).
    camera.tick_free_camera(1.0);
    camera.tick_free_camera(1.0);
    assert_eq!(free_pose(&camera), ([40.0, 0.0, 60.0], 120.0, 2.0, 0.5), "there once its seconds have run");
}

/// Behaviour: a mod's `SetCursorCapture(true)` makes the frame ask the window to capture the cursor while the city
/// view is open; `SetCursorCapture(false)` releases it, and so does the mod's session going away.
/// Why: the capture hides and locks the player's cursor; a mod must be able to give it back, and a mod that is gone
/// must not keep it.
#[test]
fn a_mods_cursor_capture_reaches_the_window_and_is_released() {
    let _stage = Stage::new();
    let (_view, _camera) = open_city_view();
    super::input::frame();
    assert!(!super::cursor_capture_wanted(), "no capture before the mod asks");

    send(vec![Command::Camera(CameraCommand::SetCursorCapture(true))]);
    super::input::frame();
    assert!(super::cursor_capture_wanted(), "the mod's capture");
    send(vec![Command::Camera(CameraCommand::SetCursorCapture(false))]);
    super::input::frame();
    assert!(!super::cursor_capture_wanted(), "released by the mod");

    send(vec![Command::Camera(CameraCommand::SetCursorCapture(true))]);
    super::input::frame();
    assert!(super::cursor_capture_wanted());
    site::uninstall();
    super::input::frame();
    assert!(!super::cursor_capture_wanted(), "released when the mod's session goes");
}

/// The id the game's query tool (the plain query, type 0) takes when it is put in the view's hand.
const QUERY_TOOL_ID: u32 = 0xc7af_928e;

/// The id of the city view's current tool; `None` with an empty hand.
fn tool_id(view: &View3DWin) -> Option<u32> {
    view.get_current_view_input_control().map(|control| control.get_id())
}

/// Behaviour: a mod's `Tool::Arm` puts the tool it names in the city view's hand (the query tool), and
/// `Tool::Disarm` empties the hand.
/// Why: arming a tool is how a mod hands the player one of the game's tools; it must be the view's current tool.
#[test]
fn a_mods_tool_is_put_in_the_city_views_hand_and_taken_back() {
    let stage = Stage::new();
    let _town = open_city();
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let (view, _camera) = open_city_view();
    assert!(view.get_current_view_input_control().is_none(), "no tool at first");

    send(vec![Command::Tool(ToolCommand::Arm(ToolRef::Query))]);
    assert_eq!(tool_id(&view), Some(QUERY_TOOL_ID), "the query tool: {:?}", stage.log());
    send(vec![Command::Tool(ToolCommand::Disarm)]);
    assert!(view.get_current_view_input_control().is_none(), "the hand is empty");
}

/// Behaviour: in live play a mod's `Env` commands reach the open city's simulator and clock: `SetPaused` pauses and
/// resumes it, `SetSimSpeed` sets its speed, `SetTimeOfDay` sets the clock's hour and minute, `SetDate` sets the
/// simulator's date and `StepTimePassage` passes one day.
/// Why: these change how the city is played; each must reach the game's own simulator once the mod's call is over.
#[test]
fn a_mods_env_commands_reach_the_citys_simulator_and_clock() {
    let stage = Stage::new();
    let town = open_city();
    let simulator: Rc<dyn SimulatorInterface> = town.simulator.clone();
    assert!(!simulator.is_paused());

    send(vec![Command::Env(EnvCommand::SetPaused(true))]);
    assert!(simulator.is_paused(), "paused: {:?}", stage.log());
    send(vec![Command::Env(EnvCommand::SetPaused(false))]);
    assert!(!simulator.is_paused(), "resumed");

    assert_ne!(simulator.get_sim_speed(), 1);
    send(vec![Command::Env(EnvCommand::SetSimSpeed(1))]);
    assert_eq!(simulator.get_sim_speed(), 1, "the speed");

    send(vec![Command::Env(EnvCommand::SetTimeOfDay { hour: 14.5 })]);
    assert_eq!((town.clock.get_hour(), town.clock.get_minute()), (14, 30), "the time of day");

    send(vec![Command::Env(EnvCommand::SetDate { year: 2005, month: 6, day: 15 })]);
    let date = simulator.get_sim_date().expect("a date");
    let day = JulianDate::to_jday(6, 15, 2005);
    assert_eq!(date.day_number(), day, "the date");

    // A day threshold of 0: the step does not wait for the day timer (the game's waits for its day's milliseconds).
    town.simulator.set_mode(4, 0, day);
    send(vec![Command::Env(EnvCommand::StepTimePassage)]);
    assert_eq!(simulator.get_sim_date().expect("a date").day_number(), day + 1, "one day passed");
}

/// A triangle of paint inside the cell whose lower corner is (`at`, `at`) metres.
fn triangle(at: f32) -> GroundShape {
    let vertex = |x, z| GroundVertex { x, z, rgba: [10, 20, 30, 200] };
    GroundShape {
        order: 0,
        texture: None,
        uv: UvMap { scale_m: 8.0, turns: 0.0, offset: [0.0, 0.0] },
        vertices: vec![vertex(at + 1.0, at + 1.0), vertex(at + 9.0, at + 1.0), vertex(at + 9.0, at + 9.0)],
        indices: vec![0, 1, 2],
    }
}

/// How many shapes the game's ground paint `layer` holds after the frame laid the mods' paint.
fn painted(layer: GroundPaintLayer) -> usize {
    super::ground::frame();
    super::grid_overlay::frame();
    layer_stats(layer).shapes
}

/// Behaviour: a mod's `Ground::SetShape` lays its shape in the game's ground paint once the frame ran, a second id
/// lays a second shape, `ClearShape` takes one away and `ClearShapes` the rest.
/// Why: the paint the terrain draws is what the player sees of a mod's shapes; the commands must reach it.
#[test]
fn a_mods_ground_shapes_reach_the_ground_paint_and_are_taken_away() {
    let stage = Stage::new();
    let _town = open_city();
    assert_eq!(painted(GroundPaintLayer::Mods), 0, "no paint before the mod");

    send(vec![Command::Ground(GroundCommand::SetShape { id: 1, shape: triangle(16.0) })]);
    assert_eq!(painted(GroundPaintLayer::Mods), 1, "the shape: {:?}", stage.log());
    send(vec![Command::Ground(GroundCommand::SetShape { id: 2, shape: triangle(48.0) })]);
    assert_eq!(painted(GroundPaintLayer::Mods), 2, "a second shape");
    send(vec![Command::Ground(GroundCommand::ClearShape { id: 1 })]);
    assert_eq!(painted(GroundPaintLayer::Mods), 1, "one taken away");
    send(vec![Command::Ground(GroundCommand::ClearShapes)]);
    assert_eq!(painted(GroundPaintLayer::Mods), 0, "all taken away");
}

/// A 2x2 data view at `origin` with two colours.
fn overlay(origin: i32) -> Box<GridOverlay> {
    Box::new(GridOverlay {
        origin: CellXZ { x: origin, z: origin },
        width: 2,
        height: 2,
        cell_span: 1,
        values: vec![0, 1, 1, 0],
        palette: vec![[200, 10, 20, 128], [1, 2, 3, 255]],
        opacity: 128,
        order: 0,
    })
}

/// Behaviour: a mod's `Overlay::SetGridOverlay` lays its data view in the game's grid overlay layer once the frame
/// ran, a second id lays a second one, `ClearGridOverlay` takes one away and `ClearGridOverlays` the rest.
/// Why: the overlay layer is what the player sees of a mod's data view.
#[test]
fn a_mods_grid_overlays_reach_the_overlay_layer_and_are_taken_away() {
    let stage = Stage::new();
    let _town = open_city();
    assert_eq!(painted(GroundPaintLayer::GridOverlays), 0, "no overlay before the mod");

    send(vec![Command::Overlay(OverlayCommand::SetGridOverlay { id: 1, overlay: overlay(2) })]);
    assert_eq!(painted(GroundPaintLayer::GridOverlays), 1, "the overlay: {:?}", stage.log());
    send(vec![Command::Overlay(OverlayCommand::SetGridOverlay { id: 2, overlay: overlay(8) })]);
    assert_eq!(painted(GroundPaintLayer::GridOverlays), 2, "a second overlay");
    send(vec![Command::Overlay(OverlayCommand::ClearGridOverlay { id: 1 })]);
    assert_eq!(painted(GroundPaintLayer::GridOverlays), 1, "one taken away");
    send(vec![Command::Overlay(OverlayCommand::ClearGridOverlays)]);
    assert_eq!(painted(GroundPaintLayer::GridOverlays), 0, "all taken away");
}

/// Every caption of `window` and the windows inside it.
fn captions(window: &av_win::WinRef) -> Vec<String> {
    let mut out = vec![window.win().caption_string()];
    for child in window.win().children().iter() {
        out.extend(captions(child));
    }
    out
}

/// The captions on screen after the frame brought the mods' windows in step.
fn on_screen(wm: &av_win::mgr::WindowManager) -> Vec<String> {
    super::ui::frame(Vec::new());
    wm.get_main_window().map(|main| captions(&main)).unwrap_or_default()
}

/// Behaviour: a mod's `Ui::SetValue` on a button of its open panel changes the caption the panel shows on screen
/// once the frame ran.
/// Why: `SetValue` is how a mod updates what its panel shows; the player sees the windows the frame builds.
#[test]
fn a_mods_set_value_changes_what_its_panel_shows() {
    let stage = Stage::new();
    let _town = open_city();
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
    av_win::services::wcm()
        .expect("a control manager")
        .set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(font));
    let (_view, _camera) = open_city_view();
    let button = UiWidget::Button { id: "go".to_owned(), label: "Go now".to_owned() };
    let tab = TabSpec { id: "one".to_owned(), title: "One".to_owned(), widgets: vec![button] };
    let panel = PanelSpec {
        id: "dash".to_owned(),
        title: "Dashboard".to_owned(),
        tabs: vec![tab],
        width: 300,
        height: 160,
        open: true,
    };
    send(vec![Command::Ui(UiCommand::RegisterPanel(panel))]);
    let shown = on_screen(&wm);
    assert!(shown.iter().any(|c| c == "Go now"), "the panel is on screen: {shown:?} {:?}", stage.log());

    let value = SettingValue::Text("Started".to_owned());
    send(vec![Command::Ui(UiCommand::SetValue { panel_id: "dash".to_owned(), widget_id: "go".to_owned(), value })]);
    let shown = on_screen(&wm);
    assert!(shown.iter().any(|c| c == "Started"), "the new caption: {shown:?} {:?}", stage.log());
    assert!(!shown.iter().any(|c| c == "Go now"), "the old caption is gone: {shown:?}");
}

// ---- Cheats, shader parameters, HUD elements, key bindings, region progress and tab widgets --------------------------

/// Behaviour: a mod's `Cheat::Execute` line reaches the game's cheat code manager, which hands it to the game object
/// that registered the code: `FPS 47` sets the open city's simulator to a target of 47 frames a second.
/// Why: `Execute` is a mod typing a cheat for the player; it must run the game's own cheat, not only be routed.
#[test]
fn a_mods_cheat_line_runs_the_games_cheat() {
    use av_iface::sl::CheatCodeManagerInterface as _;
    use av_ui::simulator::{CHEAT_SET_TARGET_FRAME_RATE, CHEAT_STRING_SET_TARGET_FRAME_RATE};

    let stage = Stage::new();
    let town = open_city();
    let codes = Rc::new(av_city::cheat_code_manager::CheatCodeManager::new());
    ctx().set_ccm(Some(codes.clone() as Rc<dyn av_iface::sl::CheatCodeManagerInterface>));
    // The simulator's own registration, as its `init` does it with a cheat code manager in place.
    let target: framework::message2::TargetRef = town.simulator.clone();
    codes.register_cheat_code(CHEAT_SET_TARGET_FRAME_RATE, CHEAT_STRING_SET_TARGET_FRAME_RATE);
    codes.add_notification2(&target, CHEAT_SET_TARGET_FRAME_RATE);
    assert_ne!(town.simulator.target_frame_rate(), 47);

    send(vec![Command::Cheat(avenue_mod_api::CheatCommand::Execute { line: "FPS 47".to_owned() })]);
    let rate = town.simulator.target_frame_rate();
    ctx().set_ccm(None);
    assert_eq!(rate, 47, "the cheat ran: {:?}", stage.log());
}

/// The probe with the `shaders` capability and one post pass that draws the first shader parameter.
const SHADER_PROBE: &str = "id = \"live-probe\"\nname = \"Live probe\"\nversion = \"0.1.0\"\napi = \"1.1\"\n\
                            kind = \"native\"\ncapabilities = [\"shaders\"]\n\
                            [[shader]]\nslot = \"post\"\nfile = \"shaders/params.wgsl\"\n\
                            [native]\nbuild = \"test\"\n";

/// A post pass whose every pixel is `params[0]`.
const PARAMS_POST: &str = "fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32> {\n    \
                           return vec4<f32>(f.params[0].xyz, 1.0);\n}\n";

/// Behaviour: a mod's `SetShaderParam` reaches the renderer: once the frame wrote the frame block
/// (`free_camera_frame`), the mod's post pass draws the parameter it set.
/// Why: a shader parameter is how a mod drives its own shaders (a sharpening strength, a tint); it must reach the
/// frame block the GPU reads, not only the runtime's table.
#[test]
fn a_mods_shader_parameter_reaches_the_frame_its_shader_draws() {
    let stage = Stage::with(SHADER_PROBE, |mods| {
        let folder = mods.join("live-probe").join("shaders");
        std::fs::create_dir_all(&folder).expect("the folder is made");
        std::fs::write(folder.join("params.wgsl"), PARAMS_POST).expect("the shader is written");
    });
    let driver = graphic::wgpu_driver::FrontDriver::new_backend_headless_display_ready(vec![(32, 24, 32)], (32, 24))
        .expect("a wgpu adapter");
    super::visuals::sync_mod_shaders(&driver);
    let pixel = || {
        super::visuals::free_camera_frame(&driver, 0.0);
        let image = driver.read_presented_pixels();
        [image[0], image[1], image[2]]
    };
    assert_eq!(pixel(), [0, 0, 0], "no parameter yet: {:?}", stage.log());

    let post = av_mods::slot_number(av_mods::ShaderSlot::Post);
    send(vec![Command::Camera(CameraCommand::SetShaderParam { slot: post, index: 0, value: [0.2, 0.4, 0.6, 1.0] })]);
    let drawn = pixel();
    let near = |got: u8, want: u8| got.abs_diff(want) <= 1;
    assert!(
        near(drawn[0], 51) && near(drawn[1], 102) && near(drawn[2], 153),
        "the parameter is drawn: {drawn:?} {:?}",
        stage.log()
    );
}

/// The HUD's snapshot of the mods' elements after the frame read them.
#[cfg(feature = "blitz-ui")]
fn hud_snapshot() -> avenue_ui::UiStateSnapshot {
    let mut snap = avenue_ui::UiStateSnapshot::default();
    crate::ui_bridge::extras::read_mods(&mut snap);
    snap
}

/// Behaviour: a mod's `Ui::RegisterHud` element is in what the HTML HUD is given (the mod's public data: its id,
/// anchor and rows); registering it again under the same id replaces its rows.
/// Why: an always-on HUD element is drawn only from that snapshot; the command must reach it.
#[cfg(feature = "blitz-ui")]
#[test]
fn a_mods_hud_element_reaches_the_huds_snapshot() {
    use avenue_mod_api::ui::{HudAnchor, HudSpec};

    let stage = Stage::new();
    assert!(hud_snapshot().mods.get("live-probe").is_none(), "nothing before the mod");
    let hud = |text: &str| {
        let widgets = vec![UiWidget::Label { id: "trips".to_owned(), text: text.to_owned() }];
        Command::Ui(UiCommand::RegisterHud(HudSpec { id: "traffic".to_owned(), anchor: HudAnchor::TopRight, widgets }))
    };
    send(vec![hud("Trips 12")]);
    let snap = hud_snapshot();
    let data = snap.mods.get("live-probe").unwrap_or_else(|| panic!("the mod's data: {:?}", stage.log()));
    assert_eq!(data["huds"][0]["id"], "traffic");
    assert_eq!(data["huds"][0]["anchor"], "TopRight");
    assert_eq!(data["huds"][0]["rows"][0]["label"], "Trips 12");

    send(vec![hud("Trips 13")]);
    let snap = hud_snapshot();
    assert_eq!(snap.mods["live-probe"]["huds"].as_array().map(Vec::len), Some(1), "replaced, not added");
    assert_eq!(snap.mods["live-probe"]["huds"][0]["rows"][0]["label"], "Trips 13");
}

/// Behaviour: a mod's `Ui::SetRegionProgress` fills the region's progress slot the HTML HUD shows, under its owner;
/// a later call for the same task moves it on.
/// Why: the region view shows a mod's long task (a region conversion) only from that slot.
#[cfg(feature = "blitz-ui")]
#[test]
fn a_mods_region_progress_reaches_the_region_slot() {
    let stage = Stage::new();
    let progress = || {
        let mut region = avenue_ui::state::RegionState::default();
        site::with_mods(|mods| {
            let ui = mods.ui_state();
            crate::ui_bridge::region::fill_mod_slots(
                ui.region_buttons(),
                ui.pending_confirms(),
                ui.region_progress(),
                &mut region,
            );
        });
        region.mod_progress.iter().map(|p| (p.id.clone(), p.owner.clone(), p.done, p.total)).collect::<Vec<_>>()
    };
    assert!(progress().is_empty(), "no task before the mod");
    let task = |done| Command::Ui(UiCommand::SetRegionProgress { id: "convert".to_owned(), done, total: 9 });
    send(vec![task(3)]);
    assert_eq!(progress(), [("convert".to_owned(), "live-probe".to_owned(), 3, 9)], "{:?}", stage.log());
    send(vec![task(8)]);
    assert_eq!(progress(), [("convert".to_owned(), "live-probe".to_owned(), 8, 9)], "moved on");
}

/// The key the probe binds (`K`) and one nobody binds (`J`).
const BOUND_KEY: u32 = 0x4B;
const FREE_KEY: u32 = 0x4A;

/// A press of `code` with no modifier, on the event pump's key path; true when the mods took it from the game.
fn press(code: u32) -> bool {
    super::input::decide_key(avenue_mod_api::KeyEvent {
        code,
        modifiers: 0,
        pressed: true,
        held: false,
        repeat: false,
        scope: super::current_scope(),
    })
}

/// Behaviour: once a mod sent `Ui::RegisterKeybinding`, a press of that key in the city view is taken from the game
/// and fires the binding's `UiAction` at the mod, once; a key nobody bound reaches the game and fires nothing.
/// Why: a key binding is a mod's shortcut; it must fire from the player's key press, and only for its own key.
#[test]
fn a_mods_key_binding_fires_from_the_key_press() {
    let stage = Stage::new();
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let view: av_win::WinRef = av_win::mgr::new_window();
    ctx().set_view3d_win(Some(view));
    ACTIONS.with(|actions| actions.borrow_mut().clear());
    assert!(!press(BOUND_KEY), "nothing bound yet");

    let binding = avenue_mod_api::ui::KeybindingSpec {
        id: "toggle-overlay".to_owned(),
        key: BOUND_KEY,
        modifiers: 0,
        label: "Overlay".to_owned(),
    };
    send(vec![Command::Ui(UiCommand::RegisterKeybinding(binding))]);
    let taken = press(BOUND_KEY);
    let other = press(FREE_KEY);
    let fired = ACTIONS.with(|actions| actions.borrow().clone());
    ctx().set_view3d_win(None);
    assert!(taken, "the bound key is the mod's: {:?}", stage.log());
    assert!(!other, "a key nobody bound is the game's");
    assert_eq!(fired, ["toggle-overlay"], "the binding fired once");
}

/// The rows the HTML HUD shows for the probe's panel `dash`, as (label, value).
#[cfg(feature = "blitz-ui")]
fn panel_rows() -> Vec<(String, String)> {
    let snap = hud_snapshot();
    let panel = snap.mod_panels.iter().find(|p| p.mod_id == "live-probe" && p.id == "dash");
    panel.map(|p| p.rows.iter().map(|r| (r.label.clone(), r.value.clone())).collect()).unwrap_or_default()
}

/// Behaviour: the widgets a mod adds to a tab of its panel with `Ui::SetWidgets` are shown in the HTML HUD's panel
/// after the tab's own; `Ui::UpdateWidget` changes what one of them shows and `Ui::ClearWidgets` takes them away,
/// leaving the tab's own.
/// Why: these commands are how a mod changes a panel after registering it; the player sees only what the HUD shows.
#[cfg(feature = "blitz-ui")]
#[test]
fn a_mods_tab_widgets_are_shown_in_its_panel_and_taken_away() {
    let stage = Stage::new();
    let own = UiWidget::Label { id: "head".to_owned(), text: "Traffic".to_owned() };
    let tab = TabSpec { id: "one".to_owned(), title: "One".to_owned(), widgets: vec![own] };
    let panel = PanelSpec {
        id: "dash".to_owned(),
        title: "Dash".to_owned(),
        tabs: vec![tab],
        width: 300,
        height: 160,
        open: true,
    };
    send(vec![Command::Ui(UiCommand::RegisterPanel(panel))]);
    let head = ("Traffic".to_owned(), String::new());
    assert_eq!(panel_rows(), [head.clone()], "the tab's own: {:?}", stage.log());

    let toggle = |value| UiWidget::Toggle { id: "night".to_owned(), label: "Night".to_owned(), value };
    let widgets = vec![toggle(false)];
    send(vec![Command::Ui(UiCommand::SetWidgets { panel_id: "dash".to_owned(), tab_id: "one".to_owned(), widgets })]);
    assert_eq!(panel_rows(), [head.clone(), ("Night".to_owned(), "Off".to_owned())], "added: {:?}", stage.log());

    let widget = Box::new(toggle(true));
    send(vec![Command::Ui(UiCommand::UpdateWidget { panel_id: "dash".to_owned(), widget })]);
    assert_eq!(panel_rows(), [head.clone(), ("Night".to_owned(), "On".to_owned())], "updated: {:?}", stage.log());

    send(vec![Command::Ui(UiCommand::ClearWidgets { panel_id: "dash".to_owned(), tab_id: "one".to_owned() })]);
    assert_eq!(panel_rows(), [head], "taken away, the tab's own stay");
}
