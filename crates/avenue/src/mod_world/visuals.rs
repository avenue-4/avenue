//! Exists only in Avenue: the free 3D camera and the WGSL shaders the mods drive, applied to the live game.
//!
//! No function of the original game matches this layer, since the original has no mods, no free camera and no
//! programmable shaders. The camera commands go to the city view's `CameraControlImpl` (`av_render::free_camera`).
//! The shaders of the running mods go to the wgpu driver (`graphic::wgpu_driver::shaders`) only when their
//! revision moved, and the frame block the mod shaders read is written once per drawn frame while a mod set is
//! installed.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use av_iface::prelude::ctx;
use av_mods::{ActiveShaders, ShaderSlot, site};
use av_render::free_camera::{self, FreeCameraLens, FreeCameraLimits, FreeCameraPose, OrthoCameraPose};
use av_render::render_3d::{PortFrameMatrices, Render3D};
use avenue_mod_api::{CameraCommand, CameraLens, CameraLimits, CameraMode, CameraPose};
use graphic::wgpu_driver::{CAS_SHARPEN_POST_WGSL, DrawClass, FrameBlock, FrontDriver, ModShaderSpec};

use crate::camera_control::CameraControlImpl;
use crate::view3_d_win::View3DWin;

/// The camera control of the open city view; `None` with no city view.
fn camera_control() -> Option<Rc<CameraControlImpl>> {
    let view = View3DWin::concrete(&ctx().try_view3d()?)?;
    let camera = view.camera.borrow().clone()?;
    CameraControlImpl::concrete(&camera)
}

thread_local! {
    /// The last Render3D the COM factory made ([`track_renderer`]).
    static RENDERER: std::cell::RefCell<std::rc::Weak<Render3D>> = const { std::cell::RefCell::new(std::rc::Weak::new()) };
}

/// Exists only in Avenue: keeps a weak handle on the 3D renderer that the COM factory creates, so the frame block
/// can read its matrices that exist only in Avenue. The renderer's class answers no interface of its concrete type.
pub fn track_renderer(renderer: Rc<Render3D>) -> Rc<Render3D> {
    RENDERER.with(|r| *r.borrow_mut() = Rc::downgrade(&renderer));
    renderer
}

/// The renderer of the open city view, when it is the one the factory made; `None` with no city view.
fn city_renderer() -> Option<Rc<Render3D>> {
    let view = ctx().try_view3d()?.get_renderer()?;
    let tracked = RENDERER.with(|r| r.borrow().upgrade())?;
    std::ptr::addr_eq(Rc::as_ptr(&view), Rc::as_ptr(&tracked)).then_some(tracked)
}

fn to_free(pose: CameraPose) -> FreeCameraPose {
    FreeCameraPose { target: pose.target, distance: pose.distance, yaw: pose.yaw, pitch: pose.pitch, roll: pose.roll }
}

fn to_ortho(pose: CameraPose) -> OrthoCameraPose {
    OrthoCameraPose {
        target: pose.target,
        yaw: pose.yaw,
        pitch: pose.pitch,
        zoom_stage: pose.zoom_stage,
        zoom_mult: pose.zoom_mult,
    }
}

/// The pose of the open city view's camera: the orthographic pose in Orthographic mode (its target the view target
/// the game's own scroll moves too, its distance the free pose's), the free pose otherwise.
pub(super) fn camera_pose() -> Option<CameraPose> {
    let cc = camera_control()?;
    let free = cc.free_pose();
    if cc.ortho_camera_active() {
        let ortho = cc.ortho_pose();
        return Some(CameraPose {
            target: cc.view_target_position.get(),
            distance: free.distance,
            yaw: ortho.yaw,
            pitch: ortho.pitch,
            roll: 0.0,
            zoom_stage: ortho.zoom_stage,
            zoom_mult: ortho.zoom_mult,
        });
    }
    Some(CameraPose {
        target: free.target,
        distance: free.distance,
        yaw: free.yaw,
        pitch: free.pitch,
        roll: free.roll,
        ..CameraPose::DEFAULT
    })
}

/// Applies one camera command the host checked (capability, finite values). With no city view it is dropped: the
/// mod cameras only exist on the city view, and a new view starts on the game's camera. A pose (or an animation's
/// end pose) goes to the orthographic camera while it is on (it has no animation: the pose is set at once), to the
/// free camera otherwise; the target bounds of the limits go to the orthographic camera, the rest to the free one.
pub(super) fn apply_camera(command: &CameraCommand) {
    let Some(cc) = camera_control() else { return };
    apply_camera_to(&cc, command);
}

/// [`apply_camera`] on the camera control `cc`.
fn apply_camera_to(cc: &CameraControlImpl, command: &CameraCommand) {
    let ok = match *command {
        CameraCommand::SetMode(mode) => {
            cc.set_camera_mode(match mode {
                CameraMode::Classic => free_camera::CameraMode::Classic,
                CameraMode::Free => free_camera::CameraMode::Free,
                CameraMode::Orthographic => free_camera::CameraMode::Orthographic,
            });
            true
        }
        CameraCommand::SetPose(pose) if cc.ortho_camera_active() => cc.set_ortho_pose(to_ortho(pose)),
        CameraCommand::SetPose(pose) => cc.set_free_pose(to_free(pose)),
        CameraCommand::SetLens(CameraLens { fov_y_deg, near, far }) => {
            cc.set_free_lens(FreeCameraLens { fov_y_deg, near, far })
        }
        CameraCommand::SetLimits(CameraLimits { pitch_min_deg, pitch_max_deg, dist_min, dist_max, target_bounds }) => {
            let free = cc.set_free_limits(FreeCameraLimits { pitch_min_deg, pitch_max_deg, dist_min, dist_max });
            cc.set_ortho_target_bounds(target_bounds) && free
        }
        CameraCommand::AnimateTo { pose, .. } if cc.ortho_camera_active() => cc.set_ortho_pose(to_ortho(pose)),
        CameraCommand::AnimateTo { pose, seconds } => cc.animate_free_to(to_free(pose), seconds),
        _ => true,
    };
    if matches!(command, CameraCommand::SetMode(_) | CameraCommand::SetLens(_)) {
        sync_view_limits(cc);
    }
    if !ok {
        crate::log_line!("[mods] the mod camera refused {command:?}");
    }
}

/// Exists only in Avenue: how far from a Free camera's eye the city is drawn, in metres. The retained scenes are
/// not replayed or captured past it and the dynamic view is not walked past it. A square of this half side around
/// an eye over any original-size city (4 km at most) holds the whole city, so only a giant city is cut.
pub(super) const FREE_DRAW_DISTANCE_M: f32 = 8192.0;

/// Exists only in Avenue: how far from a Free camera's eye vehicles and other moving objects are drawn, in metres.
/// Past it a car is a few pixels tall.
pub(super) const FREE_VEHICLE_FADE_M: f32 = 2048.0;

/// Exists only in Avenue: hands the renderer the view limits of `cc`'s camera. A Free (perspective) camera gets a
/// view cutoff of [`FREE_DRAW_DISTANCE_M`], never past its lens's far plane, and a vehicle fade of
/// [`FREE_VEHICLE_FADE_M`]; the orthographic cameras (Classic, Orthographic) have no eye distance and clear both.
/// Deterministic runs never apply them (`Render3D::port_view_cutoff`).
fn sync_view_limits(cc: &CameraControlImpl) {
    let free = cc.free_camera_active();
    let far = cc.free_camera_state().lens().far;
    av_render::render_3d::set_port_view_cutoff(free.then(|| FREE_DRAW_DISTANCE_M.min(far)));
    av_render::render_3d::set_port_vehicle_fade_distance(free.then(|| FREE_VEHICLE_FADE_M.min(far)));
}

thread_local! {
    /// The `ActiveShaders` revision last handed to the driver (`u64::MAX`: none yet).
    static INSTALLED_REVISION: Cell<u64> = const { Cell::new(u64::MAX) };
    /// Whether a mod shader set is installed, so the frame block is worth writing.
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    /// Whether the built-in CAS sharpening pass is currently installed (when no mod overrides shaders).
    static BUILTIN_CAS: Cell<bool> = const { Cell::new(false) };
    /// The strength the driver and compositor were last given (NaN before the first frame).
    static APPLIED_CAS: Cell<f32> = const { Cell::new(f32::NAN) };
    /// Whether the installed mod set has post passes of its own (they replace the built-in sharpening).
    static INSTALLED_MOD_POST: Cell<bool> = const { Cell::new(false) };
    /// When the first frame block was written: `FrameBlock::time[2]` counts from it.
    static STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The light matrix last handed to the driver (`None`: no shadow pass), so it is sent only when it moved.
    static LIGHT_VP: Cell<Option<[[f32; 4]; 4]>> = const { Cell::new(None) };
    /// The mod's sun of the last frame, so a step of the sun redraws the city view once.
    static LAST_SUN: Cell<Option<[f32; 4]>> = const { Cell::new(None) };
}

/// Whether the sun stepped since the last frame (not the first frame, not a frame where it stood still).
fn sun_moved(before: Option<[f32; 4]>, now: [f32; 4]) -> bool {
    before.is_some_and(|b| b != now)
}

/// Stops the mod shadow pass (`avenue_sample_shadow` answers 1.0) when it was on: the base and CAS sets have no
/// shadow map.
fn clear_shadow(driver: &FrontDriver) {
    if LIGHT_VP.take().is_some() {
        driver.clear_shadow_light_vp();
    }
}

/// The sharpening strength a mod's `CasStrength` render hint asks for, as `f32` bits (0.0 while no mod asks).
static SHARPEN_HINT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Serialises the tests that write the process-global [`SHARPEN_HINT`].
#[cfg(test)]
pub(super) static SHARPEN_HINT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Sets the strength a mod's `CasStrength` render hint asks for (`0.0..=1.0`; anything else is clamped, NaN counts
/// as 0). The next drawn frame applies it, so a mod's switch and slider act live.
pub fn set_sharpen_hint(strength: f32) {
    let strength = if strength.is_finite() { strength.clamp(0.0, 1.0) } else { 0.0 };
    SHARPEN_HINT.store(strength.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// The strength a mod's `CasStrength` render hint asks for (0.0 while no mod asks: the original draws no
/// sharpening).
#[must_use]
pub fn sharpen_hint() -> f32 {
    f32::from_bits(SHARPEN_HINT.load(std::sync::atomic::Ordering::Relaxed))
}

/// The developer override of the sharpening strength: `AVENUE_SHARPEN`, or `AVENUE_CAS` when that is unset
/// (`0.0..=1.0`; an unreadable value counts as 0.35).
fn env_sharpen_override() -> Option<f32> {
    if framework::vanilla::vanilla() {
        return None;
    }
    static OVERRIDE: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        let v = std::env::var("AVENUE_SHARPEN").or_else(|_| std::env::var("AVENUE_CAS")).ok()?;
        Some(v.trim().parse::<f32>().ok().filter(|x| x.is_finite()).unwrap_or(0.35).clamp(0.0, 1.0))
    })
}

/// The strength to draw: an explicit developer override wins; else none in automated runs; else the mod's.
fn wanted_sharpen_strength(env_override: Option<f32>, automated: bool, from_mod: f32) -> f32 {
    // `--vanilla`: the original draws no sharpening, whatever the environment or a mod asks.
    if framework::vanilla::vanilla() {
        return 0.0;
    }
    match env_override {
        Some(v) => v,
        None if automated => 0.0,
        None => from_mod,
    }
}

/// Built-in CAS sharpening strength for live play: `0.0` (the original's look) unless a mod's `CasStrength` render
/// hint asks for more, or `AVENUE_SHARPEN` / `AVENUE_CAS` (`0.0..=1.0`) overrides it. Read every frame.
fn builtin_sharpen_strength() -> f32 {
    wanted_sharpen_strength(env_sharpen_override(), crate::platform::automated_run(), sharpen_hint())
}

/// Where the built-in sharpening runs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CasRoute {
    /// No built-in sharpening.
    Off,
    /// Inside the compositor's single composite pass: no extra full-screen pass, and the driver's ping-pong target
    /// reaches the window without a stage copy.
    Compositor(f32),
    /// A full-screen post pass of the driver (no compositor, e.g. headless runs).
    PostPass(f32),
}

/// Chooses the route of the built-in sharpening: a mod's own post chain replaces it (the mod owns the final image),
/// else the compositor does it when there is one, else the driver's post preset.
fn cas_route(strength: f32, has_compositor: bool, mod_post: bool) -> CasRoute {
    if strength <= 0.0 || mod_post {
        CasRoute::Off
    } else if has_compositor {
        CasRoute::Compositor(strength)
    } else {
        CasRoute::PostPass(strength)
    }
}

/// Sets the compositor's sharpening (0 when there is none or it is off).
fn set_compositor_cas(strength: f32) {
    if let Some(comp) = crate::platform::frame::compositor() {
        comp.set_cas_strength(strength);
    }
}

fn install_builtin_cas(driver: &FrontDriver) {
    clear_shadow(driver);
    let route = cas_route(builtin_sharpen_strength(), crate::platform::frame::compositor().is_some(), false);
    match route {
        CasRoute::Off => {
            set_compositor_cas(0.0);
            if INSTALLED.replace(false) || BUILTIN_CAS.replace(false) {
                driver.clear_mod_shaders();
            }
        }
        CasRoute::Compositor(strength) => {
            // No driver post pass: the sharpening happens while compositing.
            if INSTALLED.replace(false) || BUILTIN_CAS.replace(false) {
                driver.clear_mod_shaders();
            }
            set_compositor_cas(strength);
        }
        CasRoute::PostPass(strength) => {
            if BUILTIN_CAS.get() {
                // Already running: only the strength moved.
                let mut params = [[0.0f32; 4]; 16];
                params[0][0] = strength;
                driver.set_frame_block(FrameBlock { params, ..FrameBlock::default() });
                return;
            }
            let spec = ModShaderSpec { post: vec![CAS_SHARPEN_POST_WGSL.to_owned()], ..ModShaderSpec::default() };
            match driver.install_mod_shaders(spec) {
                Ok(()) => {
                    INSTALLED.set(false);
                    BUILTIN_CAS.set(true);
                    let mut params = [[0.0f32; 4]; 16];
                    params[0][0] = strength;
                    driver.set_frame_block(FrameBlock { params, ..FrameBlock::default() });
                }
                Err(error) => crate::log_line!(
                    "[visuals] built-in CAS sharpen rejected (line {}, col {}): {}",
                    error.line,
                    error.column,
                    error.message
                ),
            }
        }
    }
}

/// Applies a changed built-in sharpening strength: with a mod shader set installed only the compositor's strength
/// moves (the set stays); otherwise the whole route is chosen again.
fn refresh_cas(driver: &FrontDriver) {
    if INSTALLED.get() {
        let route = cas_route(
            builtin_sharpen_strength(),
            crate::platform::frame::compositor().is_some(),
            INSTALLED_MOD_POST.get(),
        );
        set_compositor_cas(if let CasRoute::Compositor(strength) = route { strength } else { 0.0 });
    } else {
        install_builtin_cas(driver);
    }
}

/// The driver's spec of the running mods' shaders: one source per scene slot (a later mod in load order replaces an
/// earlier one's), the post passes in load order.
#[must_use]
pub fn shader_spec(active: &ActiveShaders) -> ModShaderSpec {
    let mut spec = ModShaderSpec::default();
    for shader in active.shaders() {
        let source = Some(shader.source.clone());
        match shader.slot {
            ShaderSlot::Lighting => spec.lighting = source,
            ShaderSlot::Fog => spec.fog = source,
            ShaderSlot::Water => spec.water = source,
            ShaderSlot::Sky => spec.sky = source,
            ShaderSlot::Shadow => spec.shadow = source,
            ShaderSlot::Post => spec.post.push(shader.source.clone()),
        }
    }
    spec
}

/// Turns the tagging of draws by class (terrain, buildings, the game's own shadows...) on while a mod set is
/// installed in live play, so its shaders and its shadow pass can tell the draws apart; off, the driver's class goes
/// back to `Unknown` and the draws are batched as in vanilla play.
fn set_draw_tagging(driver: &Rc<FrontDriver>, on: bool) {
    if on && !framework::clock::deterministic() {
        let driver = Rc::downgrade(driver);
        graphic::wgpu_driver::set_draw_class_tagger(Some(Rc::new(move |class| {
            if let Some(driver) = driver.upgrade() {
                driver.set_draw_class(class);
            }
        })));
    } else {
        graphic::wgpu_driver::set_draw_class_tagger(None);
        driver.set_draw_class(DrawClass::Unknown);
    }
}

/// Once per drawn frame, after `site::frame`: when the running mods' shaders changed (a mod loaded, unloaded or
/// reloaded, a `.wgsl` saved), hands the new set to the driver, or goes back to the base shaders when none is left.
/// A set the driver rejects is logged with its slot, line and column; the driver keeps drawing with the last good
/// one, so nothing stops.
pub fn sync_mod_shaders(driver: &Rc<FrontDriver>) {
    let cas_moved = APPLIED_CAS.replace(builtin_sharpen_strength()).to_bits() != builtin_sharpen_strength().to_bits();
    let Some(changed) = site::with_mods(|mods| {
        let active = mods.active_shaders();
        (active.revision() != INSTALLED_REVISION.get()).then(|| (active.revision(), shader_spec(active)))
    }) else {
        if INSTALLED.get() {
            set_draw_tagging(driver, false);
        }
        install_builtin_cas(driver);
        return;
    };
    let Some((revision, spec)) = changed else {
        // No shader change, but the sharpening strength may have (a mod's `CasStrength` hint moved).
        if cas_moved {
            refresh_cas(driver);
        }
        return;
    };
    INSTALLED_REVISION.set(revision);
    // The sharpening yields only to a mod's own post passes.
    let mod_post = !spec.post.is_empty();
    if spec.is_empty() {
        let had_mod = INSTALLED.replace(false);
        if had_mod {
            set_draw_tagging(driver, false);
            crate::log_line!("[mods] the base shaders are back");
            if builtin_sharpen_strength() <= 0.0 {
                driver.clear_mod_shaders();
            }
        }
        install_builtin_cas(driver);
        return;
    }
    match driver.install_mod_shaders(spec) {
        Ok(()) => {
            BUILTIN_CAS.set(false);
            INSTALLED.set(true);
            INSTALLED_MOD_POST.set(mod_post);
            // A mod without post passes keeps the built-in sharpening, done by the compositor; its own post chain
            // replaces it.
            let route = cas_route(builtin_sharpen_strength(), crate::platform::frame::compositor().is_some(), mod_post);
            set_compositor_cas(if let CasRoute::Compositor(strength) = route { strength } else { 0.0 });
            set_draw_tagging(driver, true);
            // A new set may have a new shadow map: the next frame hands the light matrix again.
            LIGHT_VP.set(None);
            crate::log_line!("[mods] mod shaders installed (revision {revision})");
        }
        Err(error) => crate::log_line!(
            "[mods] mod shader rejected (slot {:?}, line {}, column {}): {}; the last good set keeps drawing",
            error.slot,
            error.line,
            error.column,
            error.message
        ),
    }
}

/// Once per drawn frame: advances the free camera's animation by `dt_secs` (nothing in the game's camera mode), and
/// while mod shaders are installed writes the frame block they read and the shadow pass's light matrix:
/// - `view`, `proj` (the GL projection, clip depth -w..w) and their exact inverses from the city view's camera
///   ([`Render3D::port_frame_matrices`]), column-major as WGSL reads them;
/// - `sun_dir_view`: the lighting manager's shadow direction in eye space, or the direction of a mod's sun path
///   at this time of day (zero while its sun is down: no shadow pass then); `fog`: (start, end, 0, 0) of the
///   view's linear fog, as `ShadeIn::fog_params`;
/// - `time` = (time of day, night, seconds since the first block, 0) from the lighting manager,
///   and `params` from the mods.
pub fn free_camera_frame(driver: &FrontDriver, dt_secs: f32) {
    let cc = camera_control();
    if let Some(cc) = &cc {
        install_terrain_height_query(cc);
    }
    if let Some(cc) = &cc
        && cc.free_camera_active()
    {
        cc.tick_free_camera(dt_secs);
    }
    // This exists only in Avenue: neighbour tiles of the region take what their reader read and build
    // within the frame's budget; they are captured and replayed inside the city's own draw.
    if (av_render::region_scene::enabled() || av_render::region_scene::is_open())
        && let Some(render) = city_renderer()
    {
        crate::region_backdrop::tick(&render);
    }
    if !INSTALLED.get() {
        return;
    }
    let Some((params, sun_path)) = site::with_mods(|mods| (mods.shader_params().0, mods.sun_path())) else { return };
    let started = STARTED.get().unwrap_or_else(|| {
        let now = Instant::now();
        STARTED.set(Some(now));
        now
    });
    let (time_of_day, night) = ctx()
        .try_lighting_manager()
        .map_or((0.0, 0.0), |l| (l.get_time_of_day(), if l.is_night() { 1.0 } else { 0.0 }));
    let mut block = FrameBlock {
        time: [time_of_day, night, started.elapsed().as_secs_f32(), 0.0],
        params,
        ..FrameBlock::default()
    };
    let mut light_vp = None;
    if let Some(render) = city_renderer() {
        let mut m = render.port_frame_matrices();
        m.sun_dir = frame_sun(m.sun_dir, sun_path, time_of_day);
        fill_frame_block(&mut block, &m);
        light_vp = match cc.as_ref().filter(|cc| cc.free_camera_active()) {
            Some(cc) => {
                let pose = cc.free_pose();
                stable_shadow_light_vp(&m, pose.target, pose.distance, pose.pitch)
            }
            None => shadow_light_vp(&m, cc.as_ref().map(|cc| camera_target(cc))),
        };
        // A still view is not drawn again by itself: a step of a mod's sun redraws it once (its scenes are kept,
        // only relit), so every surface takes the new hour's light and shadows together.
        let moved = sun_moved(LAST_SUN.replace(Some(m.sun_dir)), m.sun_dir);
        if moved && sun_path.is_some() && !framework::clock::deterministic() {
            render.port_lighting_full_view_update();
        }
    }
    driver.set_frame_block(block);
    if LIGHT_VP.get() != light_vp {
        LIGHT_VP.set(light_vp);
        match light_vp {
            Some(vp) => driver.set_shadow_light_vp(vp),
            None => driver.clear_shadow_light_vp(),
        }
    }
}

thread_local! {
    /// The camera control the terrain height query was installed on.
    static TERRAIN_QUERY_FOR: std::cell::RefCell<std::rc::Weak<CameraControlImpl>> = const { std::cell::RefCell::new(std::rc::Weak::new()) };
}

/// Gives a city's camera control the terrain's height query once, so the free camera's eye never sinks under a hill
/// (`CameraControlImpl::set_terrain_height_query`). A new city opens a new camera control, which gets its own.
fn install_terrain_height_query(cc: &Rc<CameraControlImpl>) {
    let done = TERRAIN_QUERY_FOR.with(|w| std::ptr::eq(w.borrow().as_ptr(), Rc::as_ptr(cc)));
    if done {
        return;
    }
    TERRAIN_QUERY_FOR.with(|w| *w.borrow_mut() = Rc::downgrade(cc));
    cc.set_terrain_height_query(Some(Rc::new(terrain_height_at)));
}

/// The open city's ground height at world `(x, z)`, metres; 0 when no city or terrain is there.
fn terrain_height_at(x: f32, z: f32) -> f32 {
    ctx().try_city().and_then(|c| c.get_terrain()).map_or(0.0, |t| t.get_altitude(x, z))
}

/// The sun of the frame block and of the shadow pass (the direction the light travels, w = 0): the game's own
/// (`game`) unless a mod set a sun path, then the path's at `hour`, and zero (no sun, no shadow pass) while the
/// path's sun is down.
fn frame_sun(game: [f32; 4], path: Option<avenue_mod_api::SunPath>, hour: f32) -> [f32; 4] {
    match path {
        None => game,
        Some(path) => path.light_direction(hour).map_or([0.0; 4], |[x, y, z]| [x, y, z, 0.0]),
    }
}

/// The point the camera looks at: the free pose's target, else the view target (the game's and the orthographic
/// camera's, `CameraControlImpl::view_target_position`).
fn camera_target(cc: &CameraControlImpl) -> [f32; 3] {
    if cc.free_camera_active() { cc.free_pose().target } else { cc.view_target_position.get() }
}

type M4 = [[f64; 4]; 4];

/// Rows (`m[row][col]`, column vectors) of an `f32` matrix, in `f64`.
fn rows_f64(m: &[[f32; 4]; 4]) -> M4 {
    m.map(|r| r.map(f64::from))
}

/// The column-major `f32` matrix WGSL reads (`mat4x4<f32>` is four columns) of row-major `m`.
#[allow(clippy::cast_possible_truncation)]
fn to_columns(m: &M4) -> [[f32; 4]; 4] {
    [0, 1, 2, 3].map(|c| [0, 1, 2, 3].map(|r| m[r][c] as f32))
}

fn mul(a: &M4, b: &M4) -> M4 {
    [0, 1, 2, 3].map(|r| [0, 1, 2, 3].map(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

fn transform(m: &M4, v: [f64; 4]) -> [f64; 4] {
    [0, 1, 2, 3].map(|r| (0..4).map(|k| m[r][k] * v[k]).sum())
}

/// The exact inverse of a general 4x4 (cofactor expansion in `f64`); `None` when singular or not finite.
fn invert(m: &M4) -> Option<M4> {
    let a = |r: usize, c: usize| m[r][c];
    let s0 = a(0, 0) * a(1, 1) - a(1, 0) * a(0, 1);
    let s1 = a(0, 0) * a(1, 2) - a(1, 0) * a(0, 2);
    let s2 = a(0, 0) * a(1, 3) - a(1, 0) * a(0, 3);
    let s3 = a(0, 1) * a(1, 2) - a(1, 1) * a(0, 2);
    let s4 = a(0, 1) * a(1, 3) - a(1, 1) * a(0, 3);
    let s5 = a(0, 2) * a(1, 3) - a(1, 2) * a(0, 3);
    let c5 = a(2, 2) * a(3, 3) - a(3, 2) * a(2, 3);
    let c4 = a(2, 1) * a(3, 3) - a(3, 1) * a(2, 3);
    let c3 = a(2, 1) * a(3, 2) - a(3, 1) * a(2, 2);
    let c2 = a(2, 0) * a(3, 3) - a(3, 0) * a(2, 3);
    let c1 = a(2, 0) * a(3, 2) - a(3, 0) * a(2, 2);
    let c0 = a(2, 0) * a(3, 1) - a(3, 0) * a(2, 1);
    let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let d = 1.0 / det;
    let inv = [
        [
            (a(1, 1) * c5 - a(1, 2) * c4 + a(1, 3) * c3) * d,
            (-a(0, 1) * c5 + a(0, 2) * c4 - a(0, 3) * c3) * d,
            (a(3, 1) * s5 - a(3, 2) * s4 + a(3, 3) * s3) * d,
            (-a(2, 1) * s5 + a(2, 2) * s4 - a(2, 3) * s3) * d,
        ],
        [
            (-a(1, 0) * c5 + a(1, 2) * c2 - a(1, 3) * c1) * d,
            (a(0, 0) * c5 - a(0, 2) * c2 + a(0, 3) * c1) * d,
            (-a(3, 0) * s5 + a(3, 2) * s2 - a(3, 3) * s1) * d,
            (a(2, 0) * s5 - a(2, 2) * s2 + a(2, 3) * s1) * d,
        ],
        [
            (a(1, 0) * c4 - a(1, 1) * c2 + a(1, 3) * c0) * d,
            (-a(0, 0) * c4 + a(0, 1) * c2 - a(0, 3) * c0) * d,
            (a(3, 0) * s4 - a(3, 1) * s2 + a(3, 3) * s0) * d,
            (-a(2, 0) * s4 + a(2, 1) * s2 - a(2, 3) * s0) * d,
        ],
        [
            (-a(1, 0) * c3 + a(1, 1) * c1 - a(1, 2) * c0) * d,
            (a(0, 0) * c3 - a(0, 1) * c1 + a(0, 2) * c0) * d,
            (-a(3, 0) * s3 + a(3, 1) * s1 - a(3, 2) * s0) * d,
            (a(2, 0) * s3 - a(2, 1) * s1 + a(2, 2) * s0) * d,
        ],
    ];
    inv.iter().flatten().all(|v| v.is_finite()).then_some(inv)
}

/// Writes the camera matrices, the sun and the fog of `m` into `block` (see [`free_camera_frame`]). A singular
/// matrix keeps the block's identity inverse.
fn fill_frame_block(block: &mut FrameBlock, m: &PortFrameMatrices) {
    let view = rows_f64(&m.view);
    let proj = rows_f64(&m.proj);
    block.view = to_columns(&view);
    block.proj = to_columns(&proj);
    if let Some(inv) = invert(&view) {
        block.inv_view = to_columns(&inv);
    }
    if let Some(inv) = invert(&proj) {
        block.inv_proj = to_columns(&inv);
    }
    let sun = [m.sun_dir[0], m.sun_dir[1], m.sun_dir[2]].map(f64::from);
    if let Some(sun) = normalize(sun) {
        let e = transform(&view, [sun[0], sun[1], sun[2], 0.0]);
        if let Some(e) = normalize([e[0], e[1], e[2]]) {
            #[allow(clippy::cast_possible_truncation)]
            let e = e.map(|v| v as f32);
            block.sun_dir_view = [e[0], e[1], e[2], 0.0];
        }
    }
    block.fog = [m.fog_range[0], m.fog_range[1], 0.0, 0.0];
}

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (len > 1e-9 && len.is_finite()).then(|| v.map(|c| c / len))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The light box's sides, metres: never narrower than a few city blocks, never wider than the largest city.
const SHADOW_SIDE: std::ops::RangeInclusive<f64> = 128.0..=8192.0;

/// The heights about the camera target's whose surfaces the shadow map covers (valleys, roofs), metres.
const RECEIVER_BAND: [f64; 2] = [-15.0, 40.0];

/// How far towards the sun the shadow map reaches for casters, metres: a low sun's rays from tall towers are long.
const CASTER_REACH: f64 = 2000.0;

/// The light box's sides grow and shrink in steps of this many metres, so a moving camera keeps texels still.
const BOX_STEP: f64 = 8.0;

/// Where the view's four screen-corner rays cross each plane `y = h` of `heights`; a ray that does not cross a
/// plane between the near and far planes gives its end nearer that plane. `None` for a degenerate camera.
fn view_corner_hits(m: &PortFrameMatrices, heights: &[f64]) -> Option<Vec<[f64; 3]>> {
    let inv = invert(&mul(&rows_f64(&m.proj), &rows_f64(&m.view)))?;
    let unproject = |x: f64, y: f64, z: f64| {
        let p = transform(&inv, [x, y, z, 1.0]);
        (p[3].abs() > 1e-12).then(|| [p[0] / p[3], p[1] / p[3], p[2] / p[3]])
    };
    let mut hits = Vec::with_capacity(4 * heights.len());
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (near, far) = (unproject(x, y, -1.0)?, unproject(x, y, 1.0)?);
        let dy = far[1] - near[1];
        for &h in heights {
            let t = if dy.abs() > 1e-9 { ((h - near[1]) / dy).clamp(0.0, 1.0) } else { 1.0 };
            hits.push([0, 1, 2].map(|i| near[i] + (far[i] - near[i]) * t));
        }
    }
    hits.iter().flatten().all(|v| v.is_finite()).then_some(hits)
}

/// One side of the light box: the span `lo..hi` held in [`SHADOW_SIDE`] about its middle, its length rounded up to
/// [`BOX_STEP`] and its start snapped to a whole texel, so panning moves the box by whole texels. Gives the start
/// and the length.
fn light_box_side((lo, hi): (f64, f64)) -> (f64, f64) {
    let mid = (lo + hi) / 2.0;
    let span = (hi - lo).clamp(*SHADOW_SIDE.start(), *SHADOW_SIDE.end());
    let side = ((span / BOX_STEP).ceil() + 1.0) * BOX_STEP;
    let texel = side / f64::from(graphic::wgpu_driver::SHADOW_MAP_SIZE);
    (((mid - span / 2.0) / texel).floor() * texel, side)
}

/// The directional light's view-projection of the mod shadow pass (world to wgpu clip space, depth 0..1,
/// column-major): an orthographic box along the sun's shadow direction holding what the view shows of the heights
/// in [`RECEIVER_BAND`] about the camera target (else the point under the camera), reaching [`CASTER_REACH`]
/// towards the sun. The box's sides are fixed in the world (not to the camera), so its texels stay put while the
/// camera pans. `None` without a sun direction.
fn shadow_light_vp(m: &PortFrameMatrices, target: Option<[f32; 3]>) -> Option<[[f32; 4]; 4]> {
    let center = target.unwrap_or([m.camera_pos[0], 0.0, m.camera_pos[2]]).map(f64::from);
    let points = view_corner_hits(m, &RECEIVER_BAND.map(|d| center[1] + d)).unwrap_or_else(|| vec![center]);
    light_vp_over(m.sun_dir, &points)
}

/// Quantum of the stable box's radius, metres: orbiting at a fixed distance and pitch keeps the radius, and small
/// zooms or tilts keep it too.
const STABLE_RADIUS_STEP: f64 = 64.0;

/// Pitches below this (radians) count as this one when sizing the stable box, so a near-horizontal view asks for a
/// finite ground footprint.
const STABLE_MIN_PITCH: f64 = 0.35;

/// The radius of the free camera's stable shadow box about its target, metres: the ground the view reaches grows
/// with the eye distance and as the pitch flattens, rounded up to [`STABLE_RADIUS_STEP`] and held in [`SHADOW_SIDE`].
fn stable_box_radius(distance: f32, pitch: f32) -> f64 {
    let pitch = f64::from(pitch).abs().clamp(STABLE_MIN_PITCH, std::f64::consts::FRAC_PI_2);
    let reach = f64::from(distance).max(0.0) * 1.5 / pitch.sin();
    let radius = (reach / STABLE_RADIUS_STEP).ceil() * STABLE_RADIUS_STEP;
    radius.clamp(*SHADOW_SIDE.start() / 2.0, *SHADOW_SIDE.end() / 2.0)
}

/// The light matrix of a free (perspective) camera: a box about the camera's `target` whose size depends only on the
/// eye `distance` and `pitch` ([`stable_box_radius`]), not on the yaw or the frustum's corners. Orbiting at a fixed
/// distance and pitch gives the very same matrix, so the shadow map is never cleared or drawn again for it. Its
/// texels stay snapped ([`light_box_side`]).
fn stable_shadow_light_vp(m: &PortFrameMatrices, target: [f32; 3], distance: f32, pitch: f32) -> Option<[[f32; 4]; 4]> {
    let c = target.map(f64::from);
    let r = stable_box_radius(distance, pitch);
    let mut points = Vec::with_capacity(8);
    for dy in RECEIVER_BAND {
        for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            points.push([c[0] + sx * r, c[1] + dy, c[2] + sz * r]);
        }
    }
    light_vp_over(m.sun_dir, &points)
}

/// The orthographic light box along `sun_dir` that holds `points`, reaching [`CASTER_REACH`] towards the sun.
fn light_vp_over(sun_dir: [f32; 4], points: &[[f64; 3]]) -> Option<[[f32; 4]; 4]> {
    // The light travels down to the ground, whichever sign the lighting manager gives.
    let mut fwd = normalize([sun_dir[0], sun_dir[1], sun_dir[2]].map(f64::from))?;
    if fwd[1] > 0.0 {
        fwd = fwd.map(|v| -v);
    }
    let up = if fwd[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let right = normalize(cross(fwd, up))?;
    let up = cross(right, fwd);
    let extent = |axis: [f64; 3]| {
        points.iter().map(|&p| dot(axis, p)).fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
    };
    let (x0, w) = light_box_side(extent(right));
    let (y0, h) = light_box_side(extent(up));
    let (d_lo, d_hi) = extent(fwd);
    let (near, far) = (d_lo - CASTER_REACH, d_hi + BOX_STEP);
    let row = |axis: [f64; 3], scale: f64, offset: f64| [axis[0] * scale, axis[1] * scale, axis[2] * scale, offset];
    let vp = [
        row(right, 2.0 / w, -2.0 * x0 / w - 1.0),
        row(up, 2.0 / h, -2.0 * y0 / h - 1.0),
        row(fwd, 1.0 / (far - near), -near / (far - near)),
        [0.0, 0.0, 0.0, 1.0],
    ];
    Some(to_columns(&vp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_mods::ActiveShader;

    /// Behaviour: switching the city camera to Free gives the renderer a view cutoff (never past the lens's far
    /// plane, also after a lens change) and a vehicle fade distance; Orthographic and Classic clear both.
    /// Why: the hooks had no caller, so a low Free camera over a giant city walked, sorted and drew every vehicle
    /// in the whole visible city every frame, and its captures took the whole frustum.
    #[test]
    fn the_free_camera_sets_the_renderers_view_limits_and_classic_clears_them() {
        use av_render::render_3d::{port_vehicle_fade_distance, port_view_cutoff_setting};
        let cc = CameraControlImpl::new();
        apply_camera_to(&cc, &CameraCommand::SetMode(CameraMode::Free));
        let cutoff = port_view_cutoff_setting().expect("Free: a view cutoff");
        assert!(cutoff <= cc.free_camera_state().lens().far, "within the far plane: {cutoff}");
        let fade = port_vehicle_fade_distance().expect("Free: a vehicle fade");
        assert!(fade <= cutoff);
        apply_camera_to(&cc, &CameraCommand::SetLens(CameraLens { fov_y_deg: 45.0, near: 1.0, far: 1000.0 }));
        assert_eq!(port_view_cutoff_setting(), Some(1000.0), "a nearer far plane bounds the cutoff");
        apply_camera_to(&cc, &CameraCommand::SetMode(CameraMode::Orthographic));
        assert_eq!((port_view_cutoff_setting(), port_vehicle_fade_distance()), (None, None), "Orthographic");
        apply_camera_to(&cc, &CameraCommand::SetMode(CameraMode::Free));
        assert!(port_view_cutoff_setting().is_some());
        apply_camera_to(&cc, &CameraCommand::SetMode(CameraMode::Classic));
        assert_eq!((port_view_cutoff_setting(), port_vehicle_fade_distance()), (None, None), "Classic");
    }

    /// Default live play with a compositor sharpens inside the composite pass (no driver post pass, so the
    /// zero-copy 3D target stays zero-copy); a mod's own post chain replaces it; without a compositor the driver's
    /// post preset does it; strength 0 is off whatever else holds.
    #[test]
    fn the_builtin_sharpening_is_routed_by_who_owns_the_final_image() {
        assert_eq!(cas_route(0.35, true, false), CasRoute::Compositor(0.35));
        assert_eq!(cas_route(0.35, true, true), CasRoute::Off, "a mod's post chain keeps the driver's post path");
        assert_eq!(cas_route(0.35, false, false), CasRoute::PostPass(0.35));
        assert_eq!(cas_route(0.35, false, true), CasRoute::Off);
        assert_eq!(cas_route(0.0, true, false), CasRoute::Off);
        assert_eq!(cas_route(0.0, false, false), CasRoute::Off);
    }

    /// Behaviour: with no `CasStrength` hint the sharpening is 0 (the original's look); the hint's strength reaches
    /// the draw in live play, and only an explicit developer override beats it (automated runs stay 0).
    /// Why: port-only; the original never sharpens.
    #[test]
    fn the_sharpening_is_off_unless_the_mod_or_a_developer_asks() {
        assert_eq!(wanted_sharpen_strength(None, false, 0.0), 0.0, "mod off: faithful");
        assert_eq!(wanted_sharpen_strength(None, false, 0.35), 0.35, "mod on");
        assert_eq!(wanted_sharpen_strength(None, true, 0.35), 0.0, "automated runs stay faithful");
        assert_eq!(wanted_sharpen_strength(Some(0.6), true, 0.0), 0.6, "developer override");
        assert_eq!(wanted_sharpen_strength(Some(0.0), false, 0.35), 0.0, "developer override off");
    }

    /// Behaviour: in vanilla mode no sharpening is drawn, whatever a developer override, an automated run or the mod
    /// asks. Why: port-only; `--vanilla` is the original's look.
    #[test]
    fn vanilla_never_sharpens() {
        let _g = framework::vanilla::force_vanilla(true);
        assert_eq!(wanted_sharpen_strength(Some(0.6), false, 0.35), 0.0);
        assert_eq!(wanted_sharpen_strength(None, false, 0.35), 0.0);
        assert_eq!(env_sharpen_override(), None);
    }

    /// Behaviour: the free camera's light matrix is the same for every yaw at a fixed target, distance and pitch, so
    /// orbiting never clears the shadow map; a pan by whole texels or a change of bucket changes it.
    /// Why: port-only; a changed matrix clears and redraws the whole shadow map.
    #[test]
    fn the_free_light_box_ignores_the_orbit() {
        let m = camera();
        let a = stable_shadow_light_vp(&m, [500.0, 20.0, 800.0], 300.0, 0.6).expect("a sun");
        // Another yaw changes the view matrices, never the arguments the box is built from.
        let other = PortFrameMatrices { view: rows_f32_rotated(&m), ..camera() };
        assert_eq!(stable_shadow_light_vp(&other, [500.0, 20.0, 800.0], 300.0, 0.6), Some(a));
        let farther = stable_shadow_light_vp(&m, [500.0, 20.0, 800.0], 3000.0, 0.6).expect("a sun");
        assert_ne!(farther, a);
    }

    fn rows_f32_rotated(m: &PortFrameMatrices) -> [[f32; 4]; 4] {
        let mut v = m.view;
        v[0][0] = -v[0][0];
        v[2][0] = -v[2][0];
        v
    }

    /// Behaviour: the radius grows with the distance and as the pitch flattens, in whole steps, inside the side
    /// limits. Why: port-only; a quantized radius is what keeps the matrix still while the camera moves a little.
    #[test]
    fn the_stable_radius_is_quantized_and_bounded() {
        let r = stable_box_radius(300.0, 0.6);
        assert_eq!(r % STABLE_RADIUS_STEP, 0.0);
        assert_eq!(stable_box_radius(301.0, 0.6), r, "a small zoom keeps the box");
        assert!(stable_box_radius(300.0, 0.3) > r, "a flatter view reaches further");
        assert!(stable_box_radius(900.0, 0.6) > r);
        assert_eq!(stable_box_radius(1.0e9, 0.1), 4096.0);
        assert_eq!(stable_box_radius(0.0, 1.5), 64.0);
    }

    /// The hinted strength is clamped to `0.0..=1.0` and a NaN counts as off.
    #[test]
    fn the_sharpen_hint_is_clamped() {
        let _lock = SHARPEN_HINT_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        set_sharpen_hint(0.5);
        assert_eq!(sharpen_hint(), 0.5);
        set_sharpen_hint(7.0);
        assert_eq!(sharpen_hint(), 1.0);
        set_sharpen_hint(f32::NAN);
        assert_eq!(sharpen_hint(), 0.0);
        set_sharpen_hint(0.0);
    }

    /// A camera like the city view's: rotated about y and x, translated, with a GL perspective projection.
    fn camera() -> PortFrameMatrices {
        let (a, b) = (0.7f64, -0.5f64);
        let ry =
            [[a.cos(), 0.0, a.sin(), 0.0], [0.0, 1.0, 0.0, 0.0], [-a.sin(), 0.0, a.cos(), 0.0], [0.0, 0.0, 0.0, 1.0]];
        let rx =
            [[1.0, 0.0, 0.0, 0.0], [0.0, b.cos(), -b.sin(), 0.0], [0.0, b.sin(), b.cos(), 0.0], [0.0, 0.0, 0.0, 1.0]];
        let mut view = mul(&rx, &ry);
        view[0][3] = -120.0;
        view[1][3] = 35.0;
        view[2][3] = -400.0;
        let (n, f, t) = (1.0, 5000.0, (22.5f64).to_radians().tan());
        let proj = [
            [1.0 / t, 0.0, 0.0, 0.0],
            [0.0, 1.0 / t, 0.0, 0.0],
            [0.0, 0.0, -(f + n) / (f - n), -2.0 * f * n / (f - n)],
            [0.0, 0.0, -1.0, 0.0],
        ];
        #[allow(clippy::cast_possible_truncation)]
        let f32m = |m: &M4| m.map(|r| r.map(|v| v as f32));
        PortFrameMatrices {
            view: f32m(&view),
            proj: f32m(&proj),
            sun_dir: [0.3, -0.8, 0.2, 0.0],
            fog_range: [100.0, 900.0, 0.0, 0.0],
            ..PortFrameMatrices::default()
        }
    }

    fn close(a: &M4, b: &M4, eps: f64) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= eps)
    }

    /// Column-major `f32` (as WGSL reads it) back to rows.
    fn from_columns(m: &[[f32; 4]; 4]) -> M4 {
        [0, 1, 2, 3].map(|r| [0, 1, 2, 3].map(|c| f64::from(m[c][r])))
    }

    const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    /// Behaviour: the inverse is exact for a rigid view and a perspective projection, and a singular matrix has none.
    /// Why: port-only; `avenue_world_pos()` takes eye space back to world through `Frame.inv_view`, and a post pass
    /// rebuilds positions from depth through `inv_proj`.
    #[test]
    fn the_inverse_is_exact_and_refuses_singular_matrices() {
        let m = camera();
        for x in [rows_f64(&m.view), rows_f64(&m.proj)] {
            let inv = invert(&x).expect("invertible");
            assert!(close(&mul(&x, &inv), &IDENTITY, 1e-9));
            assert!(close(&mul(&inv, &x), &IDENTITY, 1e-9));
        }
        assert!(invert(&[[0.0; 4]; 4]).is_none());
        assert!(invert(&[[1.0, 2.0, 3.0, 4.0], [2.0, 4.0, 6.0, 8.0], [0.0, 0.0, 1.0, 0.0], [0.0; 4]]).is_none());
    }

    /// Behaviour: the frame block holds the camera's view and projection column-major (as WGSL's `mat4x4` reads
    /// them), `inv_view` / `inv_proj` their inverses, the sun direction in eye space (unit length) and the fog
    /// range as `ShadeIn::fog_params` (start, end).
    /// Why: port-only; the shadow pass applies `inv_view` to the draws' GL eye-space positions (shaders.rs).
    #[test]
    fn the_frame_block_holds_the_cameras_matrices_column_major() {
        let m = camera();
        let mut block = FrameBlock::default();
        fill_frame_block(&mut block, &m);
        let view = from_columns(&block.view);
        assert!(close(&view, &rows_f64(&m.view), 1e-6));
        assert!(close(&mul(&view, &from_columns(&block.inv_view)), &IDENTITY, 1e-4));
        assert!(close(&mul(&from_columns(&block.proj), &from_columns(&block.inv_proj)), &IDENTITY, 1e-4));
        let s = block.sun_dir_view;
        assert!(((s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt() - 1.0).abs() < 1e-5);
        assert_eq!(s[3], 0.0);
        assert_eq!(block.fog, [100.0, 900.0, 0.0, 0.0]);
    }

    /// Behaviour: without a mod sun path the frame keeps the game's sun; with one, the sun follows the path by the
    /// time of day, and at night there is none, so no light matrix is made.
    /// Why: port-only; a mod's sun path moves the shadows by the game's visual clock.
    #[test]
    fn a_mod_sun_path_replaces_the_games_sun_by_the_hour() {
        let game = [0.3, -0.8, 0.2, 0.0];
        assert_eq!(frame_sun(game, None, 3.0), game);
        let path = avenue_mod_api::SunPath {
            sunrise: 6.0,
            noon: 12.0,
            sunset: 18.0,
            twilight_hours: 0.0,
            peak_elevation_deg: 60.0,
            rise_heading_deg: 0.0,
        };
        let [x, y, z] = path.light_direction(9.0).expect("day");
        assert_eq!(frame_sun(game, Some(path), 9.0), [x, y, z, 0.0]);
        let night = frame_sun(game, Some(path), 22.0);
        assert_eq!(night, [0.0; 4]);
        let m = PortFrameMatrices { sun_dir: night, ..camera() };
        assert!(shadow_light_vp(&m, Some([0.0, 0.0, 0.0])).is_none());
    }

    /// Behaviour: the light's view-projection holds the ground under the screen's centre inside the 0..1 depth
    /// range, puts every point on the same sun ray on the same texel, nearer to the sun with smaller depth; with no
    /// sun there is no shadow pass.
    /// Why: port-only; `avenue_sample_shadow` reads `light_vp * world` as wgpu clip space (depth 0..1).
    #[test]
    fn the_light_matrix_maps_sun_rays_to_texels() {
        let m = camera();
        let t = ground_corners(&m, 0.0)[4];
        #[allow(clippy::cast_possible_truncation)]
        let vp = from_columns(&shadow_light_vp(&m, Some(t.map(|v| v as f32))).expect("a sun"));
        let ndc = |p: [f64; 3]| {
            let c = transform(&vp, [p[0], p[1], p[2], 1.0]);
            [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
        };
        let centre = ndc(t);
        assert!(centre[0].abs() < 1.0 && centre[1].abs() < 1.0, "{centre:?}");
        assert!((0.0..=1.0).contains(&centre[2]));
        let dir = normalize([0.3, -0.8, 0.2]).unwrap();
        let above = ndc([0, 1, 2].map(|i| t[i] - dir[i] * 50.0));
        assert!((above[0] - centre[0]).abs() < 1e-6 && (above[1] - centre[1]).abs() < 1e-6);
        assert!(above[2] < centre[2] && above[2] > 0.0);
        let no_sun = PortFrameMatrices { sun_dir: [0.0; 4], ..m };
        #[allow(clippy::cast_possible_truncation)]
        let none = shadow_light_vp(&no_sun, Some(t.map(|v| v as f32)));
        assert!(none.is_none());
    }

    /// Where the screen's four corner rays of `m` cross the ground plane `y = h`.
    fn ground_corners(m: &PortFrameMatrices, h: f64) -> Vec<[f64; 3]> {
        let inv = invert(&mul(&rows_f64(&m.proj), &rows_f64(&m.view))).expect("a camera");
        let at = |x: f64, y: f64, z: f64| {
            let p = transform(&inv, [x, y, z, 1.0]);
            [p[0] / p[3], p[1] / p[3], p[2] / p[3]]
        };
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (0.0, 0.0)]
            .map(|(x, y)| {
                let (n, f) = (at(x, y, -1.0), at(x, y, 1.0));
                let t = (h - n[1]) / (f[1] - n[1]);
                [0, 1, 2].map(|i| n[i] + (f[i] - n[i]) * t)
            })
            .to_vec()
    }

    /// Behaviour: the shadow map spends its texels on what the view shows: the ground at the screen's corners is
    /// inside it and spans most of it on both axes.
    /// Why: port-only; a box much wider than the view leaves each texel several screen pixels wide, and the shadows
    /// come out blocky and smeared instead of crisp.
    #[test]
    fn the_light_box_hugs_what_the_view_shows() {
        let m = camera();
        let corners = ground_corners(&m, 0.0);
        #[allow(clippy::cast_possible_truncation)]
        let target = corners[4].map(|v| v as f32);
        let vp = from_columns(&shadow_light_vp(&m, Some(target)).expect("a sun"));
        let ndc: Vec<[f64; 3]> = corners[..4]
            .iter()
            .map(|p| {
                let c = transform(&vp, [p[0], p[1], p[2], 1.0]);
                [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
            })
            .collect();
        for n in &ndc {
            assert!(n[0].abs() <= 1.0 && n[1].abs() <= 1.0 && (0.0..=1.0).contains(&n[2]), "{n:?}");
        }
        let span = |i: usize| {
            let (lo, hi) = ndc.iter().fold((f64::MAX, f64::MIN), |(lo, hi), n| (lo.min(n[i]), hi.max(n[i])));
            hi - lo
        };
        assert!(span(0) > 1.5 && span(1) > 1.2, "the ground spans {:.2} x {:.2} of 2 x 2", span(0), span(1));
    }

    /// Behaviour: a step of the sun counts as a move; the first frame and a sun that stood still do not.
    /// Why: port-only; a still city view is not drawn again by itself, so a sun step must redraw it once, or the
    /// ground keeps the old hour's shading while the shadow map already holds the new one.
    #[test]
    fn a_sun_step_is_a_move_and_a_still_sun_is_not() {
        let noon = [0.0, -1.0, 0.0, 0.0];
        let late = [0.6, -0.5, 0.6, 0.0];
        assert!(!sun_moved(None, noon), "the first frame draws the view anyway");
        assert!(!sun_moved(Some(noon), noon));
        assert!(sun_moved(Some(noon), late));
    }

    /// Behaviour: one source per scene slot (the later mod wins), post passes in load order.
    /// Why: port-only; `[[shader]]` load order is the plugin order, a later mod overrides as a later plugin does.
    #[test]
    fn the_spec_keeps_the_last_scene_source_and_every_post_pass() {
        let shader = |id: &str, slot, source: &str| ActiveShader {
            mod_id: av_mods::ModId::new(id).unwrap(),
            slot,
            file: "shaders/x.wgsl".into(),
            source: source.into(),
        };
        let mut active = ActiveShaders::default();
        active.replace(vec![
            shader("a", ShaderSlot::Fog, "fog a"),
            shader("a", ShaderSlot::Post, "post a"),
            shader("b", ShaderSlot::Fog, "fog b"),
            shader("b", ShaderSlot::Post, "post b"),
        ]);
        let spec = shader_spec(&active);
        assert_eq!(spec.fog.as_deref(), Some("fog b"));
        assert_eq!(spec.post, ["post a", "post b"]);
        assert!(spec.lighting.is_none());
        assert!(shader_spec(&ActiveShaders::default()).is_empty());
    }
}
