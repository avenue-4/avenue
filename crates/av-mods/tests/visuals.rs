//! The free 3D camera and WGSL shader parts of the mod API (`CameraCommand::SetMode` / `SetCameraPose`
//! / `SetCameraLens` / `SetCameraLimits` / `AnimateCameraTo` / `SetShaderParam`, `[[shader]]` files)
//! behind the `camera` and `shaders` capabilities. This exists only in Avenue: the original game has
//! no mod API, no free camera and no programmable shaders.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use av_mods::{ChoiceStore, Linked, LoadOptions, ModPaths, Mods, ShaderSlot, Timing, WorldView, run_inline};
use avenue_mod_api::CameraCommand;
use avenue_mod_api::{
    API, CameraLens, CameraLimits, CameraMode, CameraPose, CellXZ, Command, Date, Hook, Hooks, Money, MonthEvent,
    NativeMod, ObjRef, Registrar, RenderHint, RenderHintKind, SimHost, ZoneType,
};

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
    fn camera_pose(&self) -> Option<CameraPose> {
        Some(CameraPose { distance: 321.0, ..CameraPose::default() })
    }
}

const POSE: CameraPose =
    CameraPose { target: [1.0, 2.0, 3.0], distance: 500.0, yaw: 0.5, pitch: 0.7, roll: 0.0, ..CameraPose::DEFAULT };

/// On the month: reads the pose, turns the free camera on and drives it (with one value of each kind that is not a
/// number), and sets shader parameters in and out of range.
struct Director;

impl Hooks for Director {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let line = format!("pose={:?}", host.camera_pose().map(|p| p.distance));
        host.log(&line);
        host.command(Command::Camera(CameraCommand::SetMode(CameraMode::Free)));
        host.command(Command::Camera(CameraCommand::SetPose(POSE)));
        host.command(Command::Camera(CameraCommand::SetPose(CameraPose { yaw: f32::NAN, ..POSE })));
        host.command(Command::Camera(CameraCommand::SetLens(CameraLens { fov_y_deg: 50.0, near: 1.0, far: 9000.0 })));
        host.command(Command::Camera(CameraCommand::SetLens(CameraLens {
            fov_y_deg: f32::INFINITY,
            near: 1.0,
            far: 9000.0,
        })));
        host.command(Command::Camera(CameraCommand::SetLimits(CameraLimits {
            pitch_min_deg: 10.0,
            pitch_max_deg: 85.0,
            dist_min: 5.0,
            dist_max: 3000.0,
            target_bounds: None,
        })));
        host.command(Command::Camera(CameraCommand::AnimateTo { pose: POSE, seconds: 1000.0 }));
        host.command(Command::Camera(CameraCommand::AnimateTo { pose: POSE, seconds: f32::NAN }));
        host.command(Command::Camera(CameraCommand::SetShaderParam {
            slot: 5,
            index: 2,
            value: [0.25, 0.5, 0.75, 1.0],
        }));
        host.command(Command::Camera(CameraCommand::SetShaderParam { slot: 5, index: 16, value: [1.0; 4] }));
        host.command(Command::Camera(CameraCommand::SetShaderParam {
            slot: 0,
            index: 3,
            value: [f32::NAN, 0.0, 0.0, 0.0],
        }));
    }
}

fn director() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Director) } }
}

fn manifest(extra: &str) -> &'static str {
    let text = format!(
        "id = \"director\"\nname = \"director\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n{extra}\n[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

fn folders(dir: &Path) -> ModPaths {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    paths
}

fn enable(paths: &ModPaths, manifest: &str) {
    let parsed = av_mods::Manifest::parse(manifest).expect("a valid manifest");
    let mut choices = ChoiceStore::in_folder(&paths.settings_dir).load().unwrap_or_default();
    choices.set_enabled(parsed.id.clone(), true);
    choices.set_trusted(parsed.trust_key(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
}

fn load(paths: ModPaths, linked: Vec<Linked>) -> Mods {
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn load_director(dir: &Path, manifest: &'static str) -> Mods {
    let paths = folders(dir);
    enable(&paths, manifest);
    load(paths, vec![Linked { locales: &[], manifest, entry: director }])
}

fn month(mods: &mut Mods) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

fn log(mods: &Mods, id: &str) -> Vec<String> {
    mods.log_lines(id).iter().map(|line| (*line).to_owned()).collect()
}

/// `camera` declared: the camera commands come out with the values that are not numbers dropped and the animation
/// pulled into 60 s; the pose read answers; the shader parameters are dropped for lack of `shaders`.
#[test]
fn camera_commands_need_the_camera_capability_and_drop_non_numbers() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_director(dir.path(), manifest("capabilities = [\"camera\"]"));
    assert_eq!(
        month(&mut mods),
        [
            Command::Camera(CameraCommand::SetMode(CameraMode::Free)),
            Command::Camera(CameraCommand::SetPose(POSE)),
            Command::Camera(CameraCommand::SetLens(CameraLens { fov_y_deg: 50.0, near: 1.0, far: 9000.0 })),
            Command::Camera(CameraCommand::SetLimits(CameraLimits {
                pitch_min_deg: 10.0,
                pitch_max_deg: 85.0,
                dist_min: 5.0,
                dist_max: 3000.0,
                target_bounds: None
            })),
            Command::Camera(CameraCommand::AnimateTo {
                pose: POSE,
                seconds: avenue_mod_api::camera::CAMERA_ANIMATION_SECONDS
            }),
        ]
    );
    assert_eq!(mods.camera_owner().map(av_mods::ModId::as_str), Some("director"));
    let log = log(&mods, "director");
    assert!(log.iter().any(|l| l == "pose=Some(321.0)"), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("not a number")).count(), 3, "{log:?}");
    assert!(log.iter().any(|l| l.contains("clamped to 60")), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("\"shaders\"")).count(), 3, "{log:?}");
    assert_eq!(mods.shader_params().0, [[0.0; 4]; 16]);
}

/// `shaders` declared without `camera`: every camera command is dropped and the pose reads `None`; only the
/// parameter in range with finite values is stored, and its revision moves.
#[test]
fn shader_params_need_the_shaders_capability_and_stay_in_range() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_director(dir.path(), manifest("capabilities = [\"shaders\"]"));
    let before = mods.shader_params().1;
    assert_eq!(month(&mut mods), []);
    let (params, revision) = mods.shader_params();
    assert_eq!(params[2], [0.25, 0.5, 0.75, 1.0]);
    assert_eq!(params[3], [0.0; 4]);
    assert_eq!(revision, before + 1);
    assert_eq!(mods.camera_owner(), None);
    let log = log(&mods, "director");
    assert!(log.iter().any(|l| l == "pose=None"), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("\"camera\"")).count(), 8, "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("out of range or not a number")).count(), 2, "{log:?}");
}

/// The mod that turned the free camera on is disabled: the host itself turns the game's camera back on and zeroes
/// the parameters the mod set.
#[test]
fn disabling_the_camera_mod_restores_the_classic_camera() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_director(dir.path(), manifest("capabilities = [\"camera\", \"shaders\"]"));
    month(&mut mods);
    assert!(mods.camera_owner().is_some());
    assert_eq!(mods.shader_params().0[2], [0.25, 0.5, 0.75, 1.0]);
    let mut out = Vec::new();
    mods.disable_live_in(&World, "director", &mut out).expect("disabled");
    assert_eq!(
        out.last().map(|order| &order.command),
        Some(&Command::Camera(CameraCommand::SetMode(CameraMode::Classic)))
    );
    assert_eq!(mods.camera_owner(), None);
    assert_eq!(mods.shader_params().0[2], [0.0; 4]);
}

/// On the first month turns the free camera on and sets a shader parameter; on the second it panics.
struct Crasher;

static CRASHER_MONTHS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

impl Hooks for Crasher {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        assert!(CRASHER_MONTHS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0, "the crasher crashes");
        host.command(Command::Camera(CameraCommand::SetMode(CameraMode::Free)));
        host.command(Command::Camera(CameraCommand::SetShaderParam {
            slot: 5,
            index: 2,
            value: [0.25, 0.5, 0.75, 1.0],
        }));
    }
}

fn crasher() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Crasher) } }
}

/// The mod that turned the free camera on is switched off by the host (here a panic; also a budget overrun, too many
/// cuts, a failed rebuild or a failed job): as on a live disable, the game's camera comes back on and the mod's
/// parameters go back to zero, so the view is not left in a camera nobody drives.
#[test]
fn a_camera_mod_switched_off_by_the_host_restores_the_classic_camera() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = folders(dir.path());
    let manifest = manifest("capabilities = [\"camera\", \"shaders\"]");
    enable(&paths, manifest);
    let mut mods = load(paths, vec![Linked { locales: &[], manifest, entry: crasher }]);
    assert_eq!(month(&mut mods).first(), Some(&Command::Camera(CameraCommand::SetMode(CameraMode::Free))));
    assert!(mods.camera_owner().is_some());
    let mut out = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    mods.drain_control_in(&World, &mut out);
    assert!(log(&mods, "director").iter().any(|l| l.contains("switched off")), "{:?}", log(&mods, "director"));
    assert_eq!(
        out.into_iter().map(|order| order.command).collect::<Vec<_>>(),
        [Command::Camera(CameraCommand::SetMode(CameraMode::Classic))]
    );
    assert_eq!(mods.camera_owner(), None);
    assert_eq!(mods.shader_params().0[2], [0.0; 4]);
}

/// A reload keeps the camera with the mod (same id): no restore in between.
#[test]
fn reloading_the_camera_mod_keeps_the_free_camera() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_director(dir.path(), manifest("capabilities = [\"camera\", \"shaders\"]"));
    month(&mut mods);
    let mut out = Vec::new();
    mods.reload_live_in(&World, "director", &mut out).expect("reloaded");
    assert!(
        !out.iter().any(|order| order.command == Command::Camera(CameraCommand::SetMode(CameraMode::Classic))),
        "{out:?}"
    );
    assert_eq!(mods.camera_owner().map(av_mods::ModId::as_str), Some("director"));
}

fn glow_manifest(capabilities: &str) -> String {
    format!(
        "id = \"glow\"\nname = \"glow\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n{capabilities}\n\
         [[shader]]\nslot = \"post\"\nfile = \"shaders/post.wgsl\"\n"
    )
}

fn pack(paths: &ModPaths, manifest: &str, wgsl: &str) -> PathBuf {
    let path = paths.mods_dir.join(format!("glow.{}", av_mods::names::PACKAGE_EXTENSION));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("create"));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(av_mods::names::MANIFEST_FILE, options).expect("start");
    zip.write_all(manifest.as_bytes()).expect("write");
    zip.start_file("shaders/post.wgsl", options).expect("start");
    zip.write_all(wgsl.as_bytes()).expect("write");
    zip.finish().expect("finish");
    path
}

/// A content mod with a `[[shader]]`: its WGSL is active once loaded; a reload after the package was rebuilt, and
/// one after the unpacked working copy was edited, each give the new text and move the revision; a reload that
/// changes nothing leaves the revision where it was.
#[test]
fn a_shader_mod_exposes_its_wgsl_and_reloads_it_live() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = folders(dir.path());
    let manifest = glow_manifest("capabilities = [\"shaders\"]");
    pack(&paths, &manifest, "// v1\n");
    enable(&paths, &manifest);
    let mut mods = load(paths.clone(), Vec::new());
    let active = mods.active_shaders();
    assert_eq!(active.shaders().len(), 1, "{:?}", mods.problems());
    assert_eq!(active.shaders()[0].slot, ShaderSlot::Post);
    assert_eq!(active.shaders()[0].source, "// v1\n");
    let first = active.revision();
    assert!(first >= 1);

    pack(&paths, &manifest, "// v2\n");
    mods.reload_live("glow").expect("the shaders are read again");
    assert_eq!(mods.active_shaders().shaders()[0].source, "// v2\n");
    assert_eq!(mods.active_shaders().revision(), first + 1);

    mods.reload_live("glow").expect("nothing changed");
    assert_eq!(mods.active_shaders().revision(), first + 1);

    let working = paths.mods_dir.join("glow").join("shaders");
    std::fs::create_dir_all(&working).expect("the working copy");
    std::fs::write(working.join("post.wgsl"), "// v3\n").expect("write");
    mods.reload_live("glow").expect("the working copy is read");
    assert_eq!(mods.active_shaders().shaders()[0].source, "// v3\n");
    assert_eq!(mods.active_shaders().revision(), first + 2);
}

/// A `[[shader]]` in a manifest whose capability list omits `shaders` is refused when the manifest is read, so such a
/// mod never loads (the host also leaves out the shaders of a mod that lacks it, as a second line).
#[test]
fn shaders_without_the_capability_are_refused() {
    assert!(av_mods::Manifest::parse(&glow_manifest("capabilities = [\"funds\"]")).is_err());
    assert!(av_mods::Manifest::parse(&glow_manifest("capabilities = [\"shaders\"]")).is_ok());
}

/// On the month: a sun path out of range, then one with a value that is not a number.
struct SunSetter;

const WILD_SUN: avenue_mod_api::SunPath = avenue_mod_api::SunPath {
    sunrise: -1.0,
    noon: 30.0,
    sunset: 19.0,
    twilight_hours: -1.0,
    peak_elevation_deg: 95.0,
    rise_heading_deg: 400.0,
};

impl Hooks for SunSetter {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Camera(CameraCommand::SetSunPath(Some(WILD_SUN))));
        host.command(Command::Camera(CameraCommand::SetSunPath(Some(avenue_mod_api::SunPath {
            sunset: f32::NAN,
            ..WILD_SUN
        }))));
    }
}

fn sun_setter() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(SunSetter) } }
}

fn load_sun_setter(dir: &Path, manifest: &'static str) -> Mods {
    let paths = folders(dir);
    enable(&paths, manifest);
    load(paths, vec![Linked { locales: &[], manifest, entry: sun_setter }])
}

/// Behaviour: with `shaders` the sun path is kept clamped and the one that is not a number is dropped with a line in
/// the log; disabling the mod gives the game's sun back. Why: port-only; the host places the shadow map's light
/// on this path every frame, so it must never see a value out of range.
#[test]
fn a_sun_path_needs_the_shaders_capability_and_is_clamped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_sun_setter(dir.path(), manifest("capabilities = [\"shaders\"]"));
    assert_eq!(mods.sun_path(), None);
    assert_eq!(month(&mut mods), []);
    assert_eq!(mods.sun_path(), WILD_SUN.clamped());
    assert_eq!(mods.sun_path().map(|p| (p.sunrise, p.peak_elevation_deg, p.rise_heading_deg)), Some((0.0, 89.0, 40.0)));
    let log = log(&mods, "director");
    assert_eq!(log.iter().filter(|l| l.contains("sun path") && l.contains("not a number")).count(), 1, "{log:?}");
    let mut out = Vec::new();
    mods.disable_live_in(&World, "director", &mut out).expect("disabled");
    assert_eq!(mods.sun_path(), None);
}

/// Behaviour: without `shaders` the sun path is refused and the game's sun stays.
#[test]
fn a_sun_path_without_the_capability_is_refused() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_sun_setter(dir.path(), manifest("capabilities = [\"camera\"]"));
    month(&mut mods);
    assert_eq!(mods.sun_path(), None);
    let log = log(&mods, "director");
    assert_eq!(log.iter().filter(|l| l.contains("\"shaders\"")).count(), 2, "{log:?}");
}

// ---- Visual Clarity as a package shader (packet 6.5b) ---------------------------------------------------------------

/// Where a built Visual Clarity package is: the env var when set, else the folder the packet's build left it in. A
/// missing package skips the test, unless `AVENUE_NO_SKIP` is set (the merge gate), where it fails.
fn clarity_package(var: &str, default: &str) -> Option<PathBuf> {
    let path = std::env::var_os(var).map_or_else(|| PathBuf::from(default), PathBuf::from);
    if path.is_file() {
        return Some(path);
    }
    let gated = std::env::var("AVENUE_NO_SKIP").is_ok_and(|v| !v.is_empty() && v != "0");
    assert!(!gated, "{} is not built and AVENUE_NO_SKIP is set: a skip would pass with nothing run", path.display());
    eprintln!("skipped: {} is not built", path.display());
    None
}

/// Loads a Visual Clarity package (not deterministic-skipped: a play session), enables it live as the player's switch
/// does, and hands back the session.
fn clarity_session(dir: &Path, package: &Path) -> Mods {
    let paths = folders(dir);
    std::fs::copy(package, paths.mods_dir.join(format!("visual_clarity.{}", av_mods::names::PACKAGE_EXTENSION)))
        .expect("the package is copied");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    // Trusted at its own version, as the player's first confirmation does; the switch itself is the live enable.
    std::fs::write(paths.settings_dir.join("choices.toml"), "enabled = []\ntrusted = [\"visual_clarity@0.0.1\"]\n")
        .expect("choices are written");
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Play,
        spawn: run_inline(),
    });
    mods.enable_live_in(&World, "visual_clarity", &mut Vec::new()).expect("enabled");
    mods
}

/// With the new Visual Clarity package (api 1.3) the sharpening is the package's own post shader: exactly one post
/// pass is installed, its strength parameter is the setting's 0.35, and no `CasStrength` hint is held, so the
/// built-in route (`cas_route`: strength 0, and a mod post chain on top) is Off and the frame is not sharpened twice.
/// Anisotropy stays a render hint.
#[test]
fn the_new_visual_clarity_package_sharpens_with_one_post_pass_and_no_cas_hint() {
    let Some(package) = clarity_package("AVENUE_VC_PACKAGE", "/tmp/orch/wasm/w7/vc_dist/visual_clarity.citymod") else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = clarity_session(dir.path(), &package);
    let shaders = mods.active_shaders().shaders();
    assert_eq!(shaders.len(), 1, "{shaders:?}");
    assert_eq!((shaders[0].mod_id.as_str(), shaders[0].slot), ("visual_clarity", ShaderSlot::Post));
    assert!(shaders[0].source.contains("f.params[0].x"), "the package's CAS reads its strength from params[0].x");
    let post = usize::from(av_mods::slot_number(ShaderSlot::Post));
    assert_eq!(post, 5);
    assert_eq!(mods.shader_params().0[0], [0.35, 0.0, 0.0, 0.0]);
    assert_eq!(mods.render_hints().get(RenderHintKind::CasStrength), None, "the built-in route has nothing to follow");
    assert_eq!(mods.render_hints().get(RenderHintKind::Anisotropy), Some(RenderHint::Anisotropy(8)));
}

/// The old 1.1 Visual Clarity binary (no `[[shader]]`, `CasStrength` hint) still works: its hint is honoured and no
/// post pass is installed, so the built-in route keeps sharpening for it. The hint's retirement is a later decision.
#[test]
fn the_old_visual_clarity_binary_still_sets_the_cas_hint() {
    let Some(package) = clarity_package("AVENUE_VC_OLD_PACKAGE", "/tmp/orch/wasm/w3/w5_dist/visual_clarity.citymod")
    else {
        return;
    };
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = clarity_session(dir.path(), &package);
    assert!(mods.active_shaders().is_empty(), "{:?}", mods.active_shaders());
    assert_eq!(mods.render_hints().get(RenderHintKind::CasStrength), Some(RenderHint::CasStrength(35)));
    assert_eq!(mods.render_hints().get(RenderHintKind::Anisotropy), Some(RenderHint::Anisotropy(8)));
    assert_eq!(mods.shader_params().0[0], [0.0; 4]);
}

// ---- Render hints of a mod that goes away -------------------------------------------------------------------------

/// On the month: asks for sharpening, 8x anisotropy and a texture pool.
struct Hinter;

impl Hooks for Hinter {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::CasStrength(50))));
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::Anisotropy(8))));
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::TexturePoolMb(512))));
    }
}

/// On the month: asks for 4x anisotropy (it loads after `hinter`, so its hint is the one in force).
struct Keeper;

impl Hooks for Keeper {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Camera(CameraCommand::SetRenderHint(RenderHint::Anisotropy(4))));
    }
}

fn hint_manifest(id: &str) -> &'static str {
    format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n\
         capabilities = [\"render-hints\"]\n[native]\nbuild = \"test\"\n"
    )
    .leak()
}

/// Loads `hinter` alone, or `hinter` then `keeper`, both on, and runs one month.
fn load_hinters(dir: &Path, with_keeper: bool) -> Mods {
    let paths = folders(dir);
    let mut linked = vec![Linked {
        locales: &[],
        manifest: hint_manifest("hinter"),
        entry: || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Hinter) } },
    }];
    if with_keeper {
        linked.push(Linked {
            locales: &[],
            manifest: hint_manifest("keeper"),
            entry: || NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Keeper) } },
        });
    }
    for one in &linked {
        enable(&paths, one.manifest);
    }
    let mut mods = load(paths, linked);
    month(&mut mods);
    mods
}

/// Behaviour: disabling the mod that set the sharpening, anisotropy and texture pool hints drops them from the store
/// and hands the game the renderer's own values for the kinds the renderer applies (`CasStrength(0)`, off, and
/// `Anisotropy(1)`, the original's level), as orders of that mod; the texture pool, which the renderer only reads
/// from the store, is simply gone.
/// Why: W45 item 8: the renderer kept a mod's sharpening and filtering after the mod was disabled.
#[test]
fn disabling_the_hint_owner_restores_the_renderer_defaults() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_hinters(dir.path(), false);
    assert_eq!(mods.render_hints().get(RenderHintKind::CasStrength), Some(RenderHint::CasStrength(50)));
    let mut out = Vec::new();
    mods.disable_live_in(&World, "hinter", &mut out).expect("disabled");
    let orders: Vec<(&str, &Command)> = out.iter().map(|order| (order.owner.as_str(), &order.command)).collect();
    assert_eq!(
        orders,
        [
            ("hinter", &Command::Camera(CameraCommand::SetRenderHint(RenderHint::CasStrength(0)))),
            ("hinter", &Command::Camera(CameraCommand::SetRenderHint(RenderHint::Anisotropy(1)))),
        ]
    );
    assert_eq!(mods.render_hints().iter().count(), 0, "{:?}", mods.render_hints());
}

/// Behaviour: a kind another mod set later stays with that mod: disabling `hinter` resets only the sharpening, and
/// `keeper`'s anisotropy stays in force; a reload of the owner keeps its hints (same id, as the free camera).
/// Why: W45 item 8: the reset follows the owner of each kind, never a kind someone else holds.
#[test]
fn only_the_kinds_the_owner_still_holds_are_reset() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load_hinters(dir.path(), true);
    assert_eq!(mods.render_hints().set_by(RenderHintKind::Anisotropy).map(av_mods::ModId::as_str), Some("keeper"));
    let mut out = Vec::new();
    mods.reload_live_in(&World, "hinter", &mut out).expect("reloaded");
    assert!(!out.iter().any(|order| matches!(order.command, Command::Camera(_))), "{out:?}");
    assert_eq!(mods.render_hints().get(RenderHintKind::CasStrength), Some(RenderHint::CasStrength(50)));
    let mut out = Vec::new();
    mods.disable_live_in(&World, "hinter", &mut out).expect("disabled");
    let commands: Vec<&Command> = out.iter().map(|order| &order.command).collect();
    assert_eq!(commands, [&Command::Camera(CameraCommand::SetRenderHint(RenderHint::CasStrength(0)))]);
    assert_eq!(mods.render_hints().get(RenderHintKind::Anisotropy), Some(RenderHint::Anisotropy(4)));
    assert_eq!(mods.render_hints().get(RenderHintKind::CasStrength), None);
}
