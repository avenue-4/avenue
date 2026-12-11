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
    NativeMod, ObjRef, Registrar, SimHost, ZoneType,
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
