//! The `SimCity` 4 front end: what the entry point does around the framework.
//! The main thread owns the winit window (macOS requires it) and shows the game's screen. The game runs on its own thread, as the framework's loop does: the framework's startup (the app's pre-init, the COM directors, the system services, the app's init and post-init), then the run loop (pump the platform events, handle idle). The splash comes up, and 3 s later (or on a click) the region screen.
//! Platform pieces, and the front end's divergences:
//! - The Mac launcher is omitted, by the owner's decision (2026-11-15). The Mac release starts a Cocoa launcher (options window, Steam/store checks) that runs the game binary, and that binary also runs Steam authentication before starting the app. This executable skips both and goes straight to the game boot. What the launcher passed (resolution, window or full screen) comes from the game's own command-line switches and preferences. Details in docs/reference/boot.md.
//! - The intro movies (`avenue::intro_movie`) play first, in the game's own window (full screen from the start with `-f`) while the game boots: `EA_logo`, `MaxisLogo`, `SC4Intro`. Aspyr.mov (the Mac splash) is left out by the owner's decision (2026-11-19). They are off with `-intro:off`, `AVENUE_NO_INTRO=1`, and in automated runs (`AVENUE_BACKGROUND`/`AVENUE_SECONDS`).
//! - `MacDisplay` is a fixed display (`crate::platform::FixedDisplay`). Its desktop mode is the monitor's size. The largest window is the main display's usable bounds minus the window's borders and 32 (`avenue::canvas_mode::window_max_sizes`). The native resolutions come from the main display's Core Graphics modes (`avenue::mac_display_modes`), which are also the driver's video modes. The screen size is chosen from the preferences (`-r`, `-f`, `-w`, the video options' saved resolution, applied at the next start): the canvas init (`avenue::canvas_mode::canvas_init`) sets the driver's back buffer to it, and the screen hook gives the `Window` screen and the window that size. The window is not high-DPI (`SDL_WINDOW_OPENGL` only): on a Retina display it shows the mode at its logical size, each pixel drawn as a block of physical pixels. Full screen (`-f`, or the fullscreen-mode preference) is a borderless full screen window the mode is scaled to (`SDL_WINDOW_FULLSCREEN_DESKTOP`). In automated runs (`AVENUE_BACKGROUND`) the window stays minimized whatever the mode.
//! - The driver found at load is the wgpu driver on an offscreen target, registered under the class ID of the driver it replaces. `av_win::graphic_bind` composites the UI into the screen buffer through the Graphic draw path, and that buffer is what the window shows.
//! - `-w` (windowed) is added when the command line has neither `-w` nor `-f`, since the preferences otherwise start full screen.
//! - Live play only (divergence, owner request 2026-12-02): without an `-r` switch the display's logical size becomes the startup resolution (`-CustomResolution:enabled -rWxHx32` added, its full screen mode listed), so the screen is the display 1:1. `AVENUE_CLASSIC_RES=1` keeps the usual choice. Automated runs never do this.
//! - The game's data comes from `AVENUE_GAMEDATA`, else the Steam install's `GameData` (the app does not run from inside the .app bundle).
//! - The framework's shutdown phases are not run after Run: the process ends when the framework's main returns.
//! - The user directory is a sandbox copy of `~/Documents/SimCity 4/Regions` (`avenue::platform::documents_folder`). `--real-user-dir` uses the real one. The app never writes to the owner's saves by default.
//!   `cargo run -p avenue [-- args]`. Env: `AVENUE_BACKGROUND=1` opens the window minimized without focus. `AVENUE_MUTE=1` keeps the mixer running with no audio output. `AVENUE_SECONDS=n` quits after n seconds. `AVENUE_RECT=1` prints the window's rect in points as `RECT x y w h` (for `screencapture -R`). `AVENUE_SHOT=path` writes the screen of the 10th region-screen frame as a PNG, and `AVENUE_SHOT_SPLASH=path` the 10th frame of the splash. `AVENUE_ENTER_CITY=i` clicks the region's i-th city twice (signpost, then enter). `AVENUE_SHOT_CITY=path` writes the Nth frame (`AVENUE_SHOT_CITY_FRAME`, default 30) once the 3D city view exists and the region screen is gone.
//!   The frame (`avenue::platform::frame`): one wgpu device serves the driver and the window. The 3D stays on the GPU, and the GUI's screen is uploaded where it changed, then composited over it. The 3D is rasterized at the window's physical resolution (owner decision 2026-11-20: not a setting; the window's scale factor, followed when it changes), while the GUI keeps its logical size. An automated run (`AVENUE_BACKGROUND`, or `AVENUE_AUTOMATED`, which tools/sc4kit sets on every game run) renders at scale 1, so its saves and shots match on any display. The shots (`AVENUE_SHOT*`, city-input steps, Lua `shot`s) are one readback, `avenue::platform::frame::shot`: the window's frame reduced to the game's logical screen (at scale 2, the 2x2 mean, as the driver's glReadPixels reduces it). `AVENUE_FRAME_LOG=1` (or a file path) writes frame-time summaries (`frame-log` lines, p50/p99) to stderr (and the file). `AVENUE_VSYNC=1` presents at the display's rate. `AVENUE_MAX_FPS=n` caps the game loop.
//!   This exists only in Avenue: `--win32-parity` or `AVENUE_WIN32_PARITY=1` (the launcher's switch) runs the game like the 32-bit Windows release where that behaviour is known exactly, and logs one line saying so; the front end takes the flag off the game's command line. What it covers, and what it does not, is in `framework::platform_mode`.
//!   This exists only in Avenue: the frame-rate readout (`avenue::platform::fps_hud`), drawn over the window's frame outside the game's interface, in vanilla mode too. `AVENUE_FPS_HUD=<mode>` or `--fps-hud <mode>` (`off`, the default; `fps`; `fps_time`; `advanced`) picks it, and Ctrl+Shift+F cycles the modes. Never in an automated or deterministic run, and never in a screenshot.
//!   The cursor lands on the game pixel drawn under it ([`present::SurfaceMap`]): the input and the compositor share the window surface's size, which in macOS full screen on a display with a camera housing is smaller than the monitor.
//!   `AVENUE_QA_SOCKET=path` opens the interactive QA socket (`qa.rs`, driven by crates/av-qa): screenshots, input and state queries on the running game; `AVENUE_QA_IDLE_S` quits it when idle. Off in a deterministic run.
//!   The windowed game draws at the display's refresh (or `AVENUE_MAX_FPS`), rather than at the 30/20/15 fps set per sim speed. The simulator's loop runs in slices between frames with the same passes, order and wall-clock game time (`display_period_ms`, `av_ui::simulator::frame_decoupling`). `AVENUE_ORIGINAL_FPS_CAP=1` restores the 30/20/15 cap; automated runs always keep it.

mod city_input;
mod os;
mod present;
mod qa;

use av_iface::prelude::ctx;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use av_base::{Framework, Service, ServiceRef};
use av_win::platform::{CanvasEvent, CanvasEventSender, WinEventQueue};
use av_win::win::WinInterface;
use av_win::winit_input::WinitInput;
use avenue::platform::fps_hud::{FpsHud, HudMode};
use avenue::platform::text_input::ImeFocusGate;
use framework::cast::*;

/// The window's size before the canvas sets the mode (it is created hidden, except in a
/// background run, and shown at the mode's size).
const INITIAL: (u32, u32) = (1024, 768);

/// What the main thread hands the game thread before its setup: the desktop size, the largest
/// window (`NCT_GetWindowMaxSizes`), the key state the input translator publishes, and the GPU
/// the presenter made (the driver draws on the same device) with its compositor.
type Setup = (
    (u32, u32),
    (i32, i32),
    av_win::winit_input::MacKeyState,
    Option<(graphic::wgpu_driver::compositor::SharedGpu, Arc<graphic::wgpu_driver::compositor::Compositor>)>,
);

/// The game thread's note to the main thread: a frame was committed to the compositor.
#[derive(Debug, Clone, Copy)]
struct FrameReady;

/// The 3D's render scale: the window's scale factor (rounded, at least 1; 1 in an automated
/// run, `avenue::platform::frame::render_scale`), set by the main
/// thread before the game thread's setup and on every `ScaleFactorChanged` (a move to another
/// display); the game thread applies it at its next frame (`avenue::platform::frame`'s `HiDPI`).
static RENDER_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn render_scale_of(window: &Window) -> u32 {
    avenue::platform::frame::render_scale(window.scale_factor(), avenue::platform::automated_run())
}

/// Coalesces `FrameReady` wakeups from the game thread so a fast game thread (e.g. region screen
/// after removing wasted swap uploads) never floods winit's macOS user-event queue and starves
/// `AppKit`'s event loop inside `CAMetalLayer::nextDrawable`.
static FRAME_WAKE_PENDING: AtomicBool = AtomicBool::new(false);

struct App {
    window: Option<Arc<Window>>,
    /// The window's presentation (`present::Presentation`), made with the window.
    presentation: Option<present::Presentation>,
    input: Option<WinitInput>,
    sender: Option<CanvasEventSender>,
    setup_tx: Option<std::sync::mpsc::Sender<Setup>>,
    /// The mode the canvas set (`avenue::canvas_mode`), from the game thread: (w, h, full screen).
    mode_rx: std::sync::mpsc::Receiver<(u32, u32, bool)>,
    started: Instant,
    limit: Option<Duration>,
    print_rect: bool,
    /// Presents' intervals and costs (`AVENUE_FRAME_LOG`), until the presentation takes it ([`App::attach_game`]).
    present_log: Option<present::PresentLog>,
    /// Set by the game thread when its Run loop returned: the window closes then, as the
    /// original's SDL window lives until the framework quits.
    game_done: Arc<AtomicBool>,
    /// When the `AVENUE_SECONDS` quit was last sent. It is re-sent every second until the game
    /// thread ends: a quit that lands while a modal dialog is open only closes the dialog.
    limit_sent: Option<Instant>,
    quit_sender: CanvasEventSender,
    /// The generation of `av_lib::mac_cursor`'s `AppKit` state last applied to the window.
    cursor_generation: u64,
    /// Port plumbing (winit, below the cursor interface): the OS custom cursors already made, so
    /// a named cursor shown again (hovering between controls) reuses its handle.
    cursor_cache: CursorCache,
    /// Whether the boot plays the intro movies first (`avenue::intro_movie::intro_enabled`).
    want_intro: bool,
    /// The intro movie sequence while it runs, on the game window (`NCT_NewIntroMovieSequence`).
    intro: Option<IntroRun>,
    /// Whether the window opens in full screen ([`startup_full_screen`]): the intro and the game
    /// then share the one full screen window, with no switch when the canvas sets the mode.
    start_full: bool,
    /// Whether full screen takes an exclusive native video mode instead of a borderless window
    /// ([`resolve_exclusive_fullscreen`], [`fullscreen_for`]).
    exclusive_full: bool,
    /// The display captured for an exclusive full screen over the whole panel ([`os::ExclusiveDisplay`], macOS live
    /// play); dropping it gives the display back.
    exclusive_display: Option<os::ExclusiveDisplay>,
    /// Lets the game thread enter its Run loop once the intro is over ([`App::release_game`]).
    go_tx: Option<std::sync::mpsc::Sender<()>>,
    /// At least one `FrameReady` arrived since the last present; presented once in
    /// [`App::game_about_to_wait`] so `AppKit` always processes input events between presents.
    frame_pending: bool,
    /// This exists only in Avenue, for mods: it marks the input events for the mods' `MouseInput` / `Key` hooks
    /// and puts their cursor capture on the window (`avenue::mod_world::input`).
    mod_input: avenue::mod_world::MainThreadInput,
    /// The game's screen (the canvas's mode), which the compositor stretches over the window's surface.
    canvas: (u32, u32),
    /// This exists only in Avenue: the frame-rate readout drawn over each present (`avenue::platform::fps_hud`),
    /// until the presentation takes it ([`App::attach_game`]).
    fps_hud: Option<FpsHud>,
    /// Whether the readout may show at all (not in an automated run): its hotkey is the game's key otherwise.
    hud_allowed: bool,
    /// The keyboard's modifiers, for the readout's hotkey ([`is_hud_hotkey`]).
    modifiers: winit::keyboard::ModifiersState,
    /// This exists only in Avenue: the window takes text input only while a text box has the keyboard
    /// (`avenue::platform::text_input`).
    ime_gate: ImeFocusGate,
    /// The hotkey took the F key's press: its repeats and its release are taken too, so the game never sees half
    /// a key.
    hud_key_held: bool,
}

/// `GetIndexOfSwitch(name, 0)` (`avenue::app::prefs::cmdline`) as `ReadCommandLine` asks it: an
/// argument that is one of the prefixes `/`, `-`, `\` followed by `name`, case-insensitive.
fn has_switch(args: &[String], name: &str) -> bool {
    args.iter().any(|a| {
        let b = a.as_bytes();
        b.len() >= 2 && b"/-\\".contains(&b[0]) && a[1..].eq_ignore_ascii_case(name)
    })
}

/// A front-end switch with a value, `flag <value>` or `flag=<value>`, taken off the command line: the other
/// arguments and the value given last, if any. The game's own command-line reader never sees the switch.
fn split_value_flag(args: &[String], flag: &str) -> (Vec<String>, Option<String>) {
    let mut rest = Vec::with_capacity(args.len());
    let mut value = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == flag {
            value = it.next().cloned().or(value);
        } else if let Some(v) = arg.strip_prefix(flag).and_then(|v| v.strip_prefix('=')) {
            value = Some(v.to_owned());
        } else {
            rest.push(arg.clone());
        }
    }
    (rest, value)
}

/// The front end's `--ui-theme <name>` (or `--ui-theme=<name>`) taken off the command line: the other arguments
/// and the theme named last, if any.
fn split_ui_theme(args: &[String]) -> (Vec<String>, Option<String>) {
    split_value_flag(args, "--ui-theme")
}

/// This exists only in Avenue: the frame-rate readout's mode at start, `--fps-hud <mode>` over `AVENUE_FPS_HUD`
/// (an unknown name is off).
fn fps_hud_mode(args: &[String], env: Option<&str>) -> HudMode {
    let (_, arg) = split_value_flag(args, HudMode::FLAG);
    HudMode::from_sources(arg.as_deref(), env)
}

/// The frame-rate readout's hotkey: Ctrl+Shift+F, no other modifier. Every F key and Ctrl+F (dispatch fire)
/// are game shortcuts; Ctrl+Shift+F is none.
fn is_hud_hotkey(key: winit::keyboard::PhysicalKey, mods: winit::keyboard::ModifiersState) -> bool {
    key == winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyF)
        && mods.control_key()
        && mods.shift_key()
        && !mods.alt_key()
        && !mods.super_key()
}

/// What the frame-rate readout's hotkey makes of one key event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudKey {
    /// Not the hotkey's: the game gets it.
    Game,
    /// The hotkey's press: the readout shows its next mode, and the game never sees the key.
    Cycle,
    /// A repeat or the release of the hotkey's press: taken from the game too, whatever the modifiers are by then.
    Taken,
}

/// The hotkey's reading of a key event (`held`: the hotkey took the F key's press and it is still down). In a run
/// where the readout may not show (`allowed` false) every key goes to the game.
fn hud_key(
    held: &mut bool,
    key: winit::keyboard::PhysicalKey,
    pressed: bool,
    mods: winit::keyboard::ModifiersState,
    allowed: bool,
) -> HudKey {
    if key != winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyF) {
        return HudKey::Game;
    }
    if !pressed {
        return if std::mem::take(held) { HudKey::Taken } else { HudKey::Game };
    }
    if *held {
        return HudKey::Taken;
    }
    if !allowed || !is_hud_hotkey(key, mods) {
        return HudKey::Game;
    }
    *held = true;
    HudKey::Cycle
}

/// This exists only in Avenue. Text an input method composed while a text box has the keyboard (a dead key's
/// accented letter, a word of an East Asian input method) arrives as one commit, without its key: the game takes it
/// as it takes typed text, one character message per byte of its UTF-8, control bytes left out.
fn send_composed_text(sender: &CanvasEventSender, text: &str) {
    for b in text.bytes().filter(|b| *b >= 0x20 && *b != 0x7F) {
        let key = i32::from(b.cast_signed()).cast_unsigned();
        sender.send(CanvasEvent::Key { kind: av_win::message::msg::CHARACTER, key, key_flags: 0, repeat: 0 });
    }
}

/// The cursor at (`x`, `y`) physical pixels of the window goes to the game as the game pixel drawn there: the
/// same map the compositor's present stretches the screen by ([`present::SurfaceMap`]).
fn route_cursor_moved(input: &mut WinitInput, map: present::SurfaceMap, x: f64, y: f64) {
    let (x, y) = map.to_canvas(x, y);
    input.cursor_moved_logical(x, y);
}

/// This exists only in Avenue: the HTML HUD's theme, from `--ui-theme` or `AVENUE_HTML_UI`. A build
/// without the `blitz-ui` feature has no HTML HUD and says so when one is asked for.
fn select_ui_theme() {
    if framework::vanilla::vanilla() {
        return;
    }
    let (_, theme) = split_ui_theme(&std::env::args().collect::<Vec<_>>());
    #[cfg(feature = "blitz-ui")]
    if let Some(theme) = &theme {
        avenue::ui_bridge::select(theme);
    }
    #[cfg(not(feature = "blitz-ui"))]
    {
        let asked = theme.or_else(|| std::env::var("AVENUE_HTML_UI").ok());
        if asked.is_some_and(|t| !t.trim().is_empty() && !t.trim().eq_ignore_ascii_case("classic")) {
            framework::av_info!(
                "engine",
                "this build has no HTML HUD (build with --features blitz-ui): the classic UI is used"
            );
        }
    }
}

/// The front end's switch that makes the game run as the original (`framework::vanilla`).
const VANILLA_FLAG: &str = "--vanilla";

/// The front end's switch for the real user directory ([`real_user_dir_flag`]).
const REAL_USER_DIR_FLAG: &str = "--real-user-dir";

/// Reads `--vanilla` and `AVENUE_VANILLA` and turns vanilla mode on for the process. Before any thread exists.
fn vanilla_flag() {
    let asked = std::env::args_os().skip(1).any(|a| a == VANILLA_FLAG) || framework::vanilla::parse_env_vanilla();
    if asked {
        framework::vanilla::set_vanilla(true);
        framework::av_info!(
            "engine",
            "VANILLA mode (all Avenue mods, shaders, UI themes, and live enhancements disabled)"
        );
        // The frame path reads this one itself: the layered UI over the 3D view is an enhancement.
        // SAFETY: before any other thread exists.
        unsafe { std::env::set_var("AVENUE_UI_SKIP_OVER_VIEW", "0") };
    }
}

/// Reads `--win32-parity` and `AVENUE_WIN32_PARITY` (`framework::platform_mode`) and sets the process's mode, before
/// any game code draws a random number. Logs one line when Win32 parity is on.
fn win32_parity_flag() {
    if framework::platform_mode::init_from_process() == framework::platform_mode::PlatformMode::Win32 {
        framework::av_info!(
            "engine",
            "WIN32 parity mode (live play: the Windows C runtime's rand() and RAND_MAX; see framework::platform_mode)"
        );
    }
}

/// The command line the game thread hands `sInit`: `--real-user-dir`, `--vanilla`, `--win32-parity`, `--ui-theme`
/// and `--fps-hud` (front-end only) dropped, a
/// program name when there is none, and "-w" added when there is neither -w nor -f (see the
/// module doc: the preferences block starts full screen).
fn game_command_line(raw: impl IntoIterator<Item = String>) -> Vec<String> {
    let raw: Vec<String> = raw.into_iter().collect();
    let (raw, _) = split_ui_theme(&raw);
    let (raw, _) = split_value_flag(&raw, HudMode::FLAG);
    let front_end_only = |a: &str| {
        [REAL_USER_DIR_FLAG, VANILLA_FLAG, EXCLUSIVE_FULLSCREEN_FLAG].contains(&a)
            || framework::platform_mode::cli_flag_value(a).is_some()
    };
    let mut args: Vec<String> = raw.into_iter().filter(|a| !front_end_only(a)).collect();
    if args.is_empty() {
        args.push("SimCity 4".into());
    }
    if !has_switch(&args[1..], "f") && !has_switch(&args[1..], "w") {
        args.push("-w".into());
    }
    args
}

/// Live play divergence (owner request 2026-12-02): `-CustomResolution:enabled` and `-r{w}x{h}x32` are appended for `native` (the display's logical size, `avenue::canvas_mode::native_startup_resolution`), so the command-line reader takes it as the resolution and the startup-resolution check keeps it rather than rounding it to a 4:3 size.
/// Nothing is added when `native` is `None` (automated runs, `AVENUE_CLASSIC_RES=1`, a display outside the bounds), when the command line has its own resolution switch (`-r` or `-R`, then a digit, optionally quoted), or a `CustomResolution` switch (its value is the user's).
/// The reader takes the first argument starting with `-r`, so the pair goes ahead of any other such argument (`-radio:off`).
fn with_native_resolution(mut args: Vec<String>, native: Option<(u32, u32)>) -> Vec<String> {
    let Some((w, h)) = native else { return args };
    let starts_with_r = |a: &String| {
        let b = a.as_bytes();
        b.len() >= 2 && b[0] == b'-' && b[1].eq_ignore_ascii_case(&b'r')
    };
    let r_switch = args.iter().skip(1).filter(|a| starts_with_r(a)).any(|a| {
        let value = &a.as_bytes()[2..];
        value.strip_prefix(b"\"").unwrap_or(value).first().is_some_and(u8::is_ascii_digit)
    });
    let custom = args.iter().skip(1).any(|a| {
        let b = a.as_bytes();
        b.len() >= 2 && b"/-\\".contains(&b[0]) && a[1..].to_ascii_lowercase().starts_with("customresolution")
    });
    if r_switch || custom {
        return args;
    }
    let at = args.iter().skip(1).position(starts_with_r).map_or(args.len(), |i| i + 1);
    args.splice(at..at, ["-CustomResolution:enabled".into(), format!("-r{w}x{h}x32")]);
    args
}

/// The native startup resolution for this run ([`with_native_resolution`]): live play only, unless
/// `AVENUE_CLASSIC_RES=1` keeps the original's choice.
fn live_native_resolution(desktop: (u32, u32)) -> Option<(u32, u32)> {
    if framework::vanilla::vanilla()
        || avenue::platform::automated_run()
        || framework::clock::deterministic()
        || std::env::var("AVENUE_CLASSIC_RES").as_deref() == Ok("1")
    {
        return None;
    }
    avenue::canvas_mode::native_startup_resolution(desktop)
}

/// Whether the game runs full screen, known before the boot so the one window starts that way. The intro plays in it, and the canvas's mode later finds it already full screen.
/// The command-line reader sets the full screen flag for `-f` and clears it for `-w`, in that order, so `-w` wins. The saved preference never reaches the boot, because [`game_command_line`] always passes one of the two. A background run stays a minimized window whatever the mode (`App::apply_mode`).
/// Startup video settings (`apply_startup_video`) may still force full screen later (a desktop depth other than 16/32, or a desktop smaller than the resolution). `apply_mode` switches then.
fn startup_full_screen(args: &[String], background: bool) -> bool {
    !background && has_switch(args, "f") && !has_switch(args, "w")
}

/// The full screen change `apply_mode` makes: `Some(want)` only when the window is not already
/// in that state, so a window that started full screen ([`startup_full_screen`]) is not toggled
/// again (a second macOS Space transition) when the canvas sets the same mode.
fn fullscreen_change(is_full: bool, want_full: bool) -> Option<bool> {
    (is_full != want_full).then_some(want_full)
}

/// Opts into exclusive full screen ([`resolve_exclusive_fullscreen`]); front-end only, never on the game's command line.
const EXCLUSIVE_FULLSCREEN_FLAG: &str = "--exclusive-fullscreen";

/// Whether full screen asks for an exclusive video mode instead of a borderless window: the
/// `--exclusive-fullscreen` switch, or `AVENUE_EXCLUSIVE_FULLSCREEN` set to anything but empty, `0`, `false` or `off`.
/// Exclusive full screen at the monitor's native mode lets macOS promote the `CAMetalLayer` to Direct-to-Display.
fn resolve_exclusive_fullscreen(env: Option<&str>, args: &[String]) -> bool {
    let env_on = env.is_some_and(|v| {
        let v = v.trim();
        !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"))
    });
    env_on || args.iter().skip(1).any(|a| a == EXCLUSIVE_FULLSCREEN_FLAG)
}

/// The exclusive mode among `modes` (each a handle with its pixel size and refresh rate in millihertz):
/// the monitor's native pixel size when one mode has it, else the largest pixel count, at the highest refresh
/// rate of that size. `None` without modes.
fn choose_exclusive_video_mode<T>(
    modes: impl IntoIterator<Item = (T, (u32, u32), u32)>,
    monitor_size: (u32, u32),
) -> Option<T> {
    let modes: Vec<(T, (u32, u32), u32)> = modes.into_iter().collect();
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    let size = if modes.iter().any(|m| m.1 == monitor_size) {
        monitor_size
    } else {
        modes.iter().map(|m| m.1).max_by_key(|&s| (pixels(s), s))?
    };
    modes.into_iter().filter(|m| m.1 == size).max_by_key(|m| m.2).map(|m| m.0)
}

/// Whether an exclusive full screen captures the display itself ([`os::ExclusiveDisplay`]) instead of taking
/// winit's: only when explicitly opted in via `AVENUE_MACOS_SIMPLE_EXCLUSIVE=1` (internal ProMotion panels
/// perform better and avoid 60 Hz drops on winit's exclusive mode, whereas external tearing-capable displays
/// benefit from full-panel capture), where the platform has the capture (`supported`), in live play (never
/// `deterministic`), and on a shown window (never `background`).
fn simple_exclusive_wanted(
    exclusive: bool,
    opt_in: bool,
    supported: bool,
    deterministic: bool,
    background: bool,
) -> bool {
    exclusive && opt_in && supported && !deterministic && !background
}

/// The full screen a window takes on `monitor`: exclusive at its native mode ([`choose_exclusive_video_mode`])
/// when `exclusive` and the monitor lists such a mode, else borderless on the current monitor.
fn fullscreen_for(monitor: Option<winit::monitor::MonitorHandle>, exclusive: bool) -> winit::window::Fullscreen {
    let mode = monitor.filter(|_| exclusive).and_then(|m| {
        let size = m.size();
        choose_exclusive_video_mode(
            m.video_modes().map(|v| {
                let s = v.size();
                let hz = v.refresh_rate_millihertz();
                (v, (s.width, s.height), hz)
            }),
            (size.width, size.height),
        )
    });
    match mode {
        Some(mode) => winit::window::Fullscreen::Exclusive(mode),
        None => {
            if exclusive {
                framework::av_info!("engine", "exclusive full screen: no native video mode, borderless instead");
            }
            winit::window::Fullscreen::Borderless(None)
        }
    }
}

/// The intro sequence's setup runs on the main thread, while the game thread still waits for its setup:
/// the movie player, the sequence state and this turn's SDL events.
/// Unlike the original game, the movies do not get a window of their own. A separate movie window would
/// close and reopen before the game's window appeared and change size. Here the movies play on the game's
/// window itself, already full screen when the game will be (`App::start_full`). The `AVPlayerLayer` goes
/// on its content view above the presenter's layer and comes off when the sequence ends. It is one window
/// from the first movie to the game. Where the OS module has no movie player (`os::IntroPlayer::new` gives
/// None), there is no sequence.
/// Unlike the original game, the game thread runs its boot (the data, the services, the canvas's mode)
/// while the movies play, and enters its Run loop (first paint, the splash's 3 s timer) when they end
/// (`App::release_game`).
struct IntroRun {
    seq: avenue::intro_movie::IntroSequence,
    player: os::IntroPlayer,
    events: Vec<avenue::intro_movie::IntroEvent>,
    window: Arc<Window>,
    /// (index, started) last printed.
    logged: (usize, bool),
    t0: Instant,
}

impl IntroRun {
    /// The sequence on the game's window (see the type's doc for the divergence from the
    /// original's own `SDL_CreateWindow`).
    fn start(window: Arc<Window>) -> Option<IntroRun> {
        let player = os::IntroPlayer::new(&window)?;
        let video = std::env::var_os("AVENUE_GAMEDATA").map(std::path::PathBuf::from)?.join("Video");
        // A windowed window is created hidden until apply_mode; the original's intro window
        // (NCT_NewIntroMovieSequence, SDL_CreateWindow) is shown at once, so the movies show
        // here (owner report 2026-12-01: the intro played in a window that never appeared).
        // A full screen one is already shown (create_game_window).
        if std::env::var_os("AVENUE_BACKGROUND").is_none() && window.is_visible() != Some(true) {
            window.set_visible(true);
            window.focus_window();
        }
        // The OS arrow would sit over the movies; the game's own cursor takes over in `App::release_game`.
        window.set_cursor_visible(false);
        Some(IntroRun {
            seq: avenue::intro_movie::IntroSequence::new(video),
            player,
            events: Vec::new(),
            window,
            logged: (usize::MAX, false),
            t0: Instant::now(),
        })
    }

    /// The window's events as the SDL events the loop reads (`SDL_QUIT`, `SDL_KEYDOWN`,
    /// `SDL_MOUSEBUTTONDOWN`); the rest are dropped, as `SDL_PeepEvents`' consumer ignores them.
    fn window_event(&mut self, event: &WindowEvent) {
        use avenue::intro_movie::IntroEvent;
        match event {
            WindowEvent::CloseRequested => self.events.push(IntroEvent::Quit),
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() => {
                self.events.push(IntroEvent::KeyDown);
            }
            WindowEvent::MouseInput { state, .. } if state.is_pressed() => {
                self.events.push(IntroEvent::MouseButtonDown);
            }
            _ => {}
        }
    }
}

/// This exists only in Avenue: `AVENUE_SECONDS` quits without the "save the city?" dialog
/// (automation).
/// Read by the canvas queue's quit handler (`MacRequestQuit`) on the game thread.
static AUTOMATION_QUIT: AtomicBool = AtomicBool::new(false);

impl ApplicationHandler<FrameReady> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.intro.is_some() {
            return;
        }
        if self.window.is_some() {
            return;
        }
        let window = self.create_game_window(el);
        // The presenter (its layer on the view) and the game thread's setup first: the boot runs
        // while the movies play, and the movie layer goes above the presenter's.
        self.attach_game(&window);
        if std::mem::take(&mut self.want_intro) {
            self.intro = IntroRun::start(window);
        }
        if self.intro.is_none() {
            self.release_game();
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(intro) = self.intro.as_mut() {
            if id == intro.window.id() {
                intro.window_event(&event);
            }
            // The window's size still reaches the movie (a full screen transition, the canvas's
            // mode) and the presenter and the input, so the game takes the window as it is;
            // keys and clicks stay the intro's.
            if matches!(event, WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. }) {
                intro.player.fit();
                self.game_window_event(&event);
            }
            return;
        }
        self.game_window_event(&event);
    }

    /// The game thread committed a frame: mark it pending for [`App::game_about_to_wait`] so at
    /// most one present runs per `RunLoop` iteration after `AppKit` has processed mouse/keyboard input
    /// (avoiding `CAMetalLayer::nextDrawable` starving the macOS event loop).
    fn user_event(&mut self, _el: &ActiveEventLoop, _event: FrameReady) {
        if self.intro.is_none() {
            self.frame_pending = true;
        } else {
            FRAME_WAKE_PENDING.store(false, Ordering::Release);
        }
    }

    /// This exists only in Avenue, for mods: the raw mouse motion while a mod holds the cursor captured
    /// (a locked cursor sends no `CursorMoved`).
    fn device_event(&mut self, _el: &ActiveEventLoop, _id: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        if let winit::event::DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.intro.is_none()
            && self.mod_input.captured()
        {
            self.mod_input.raw_motion(&self.quit_sender, dx, dy);
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.intro.is_some() {
            // The boot runs meanwhile: its mode goes to the window now (the movie follows the
            // window), so the game starts in a window already at its size.
            while let Ok((w, h, full)) = self.mode_rx.try_recv() {
                self.apply_mode(w, h, full);
            }
            if self.game_done.load(Ordering::Acquire) {
                // The boot failed (sInit) or panicked: nothing to hand the window to.
                el.exit();
                return;
            }
        }
        if let Some(intro) = self.intro.as_mut() {
            let events = std::mem::take(&mut intro.events);
            let step = intro.seq.step(&mut intro.player, &events);
            {
                use avenue::intro_movie::MoviePlayer;
                let now = (intro.seq.index(), intro.player.started());
                if now != intro.logged {
                    intro.logged = now;
                    if now.1 {
                        framework::av_info!(
                            "engine",
                            "intro: {} playing at {:.1}s",
                            avenue::intro_movie::MOVIE_LIST[now.0],
                            intro.t0.elapsed().as_secs_f64()
                        );
                    }
                }
            }
            if let avenue::intro_movie::IntroStep::Finished { quit } = step {
                framework::av_info!("engine", "intro: done at {:.1}s (quit={quit})", intro.t0.elapsed().as_secs_f64());
                if quit {
                    // A quit during the intro ends the process at once.
                    self.release_display();
                    std::process::exit(0);
                }
                // The player closes (its layer off the view) and the game, already attached and
                // booted, draws into the same window: where the original destroys the SDL window
                // and AppStart opens its own.
                self.intro = None;
                self.release_game();
            } else {
                el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16)));
                return;
            }
        }
        self.game_about_to_wait(el);
    }

    /// The event loop ends: a captured display is given back while the window is still alive.
    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.release_display();
    }
}

impl App {
    /// The one window of the run, at the game's size: the intro plays on it first (B0391),
    /// then `attach_game` hands it to the presenter and the input.
    fn create_game_window(&mut self, el: &ActiveEventLoop) -> Arc<Window> {
        // This exists only in Avenue: the AV4 icon in the Dock and app switcher (macOS) and on the window (title
        // bar, taskbar, Alt+Tab elsewhere), not the generic executable's.
        os::set_app_icon();
        let attrs = Window::default_attributes()
            .with_window_icon(os::window_icon())
            // The product name and its release version (see `avenue::window_title`).
            .with_title(avenue::window_title())
            .with_inner_size(winit::dpi::LogicalSize::new(f64::from(INITIAL.0), f64::from(INITIAL.1)))
            .with_resizable(false);
        // This exists only in Avenue, for automated runs while the owner uses the Mac:
        // AVENUE_BACKGROUND=1 opens the window without taking focus and minimizes it (the game
        // screen and the AVENUE_SHOT* captures come from the game's own buffer, not from the
        // window).
        let background = std::env::var_os("AVENUE_BACKGROUND").is_some();
        // Full screen (startup_full_screen): made full screen as it is created and shown at once,
        // as the original's full screen intro window is, so the intro plays full screen and the
        // canvas's mode later finds the window as it wants it (winit sets the full screen state
        // before ordering the window in, so it is never seen at its windowed size). Windowed:
        // hidden until the canvas sets the mode (apply_mode) or the intro shows it, as
        // SetupDisplay creates the window only then.
        // An exclusive full screen that captures the display (simple_exclusive_wanted) starts from a shown plain
        // window: winit's own exclusive full screen would enter a Spaces full screen first.
        let simple = self.start_full && self.simple_exclusive(background);
        let attrs = if background {
            attrs.with_active(false)
        } else if simple {
            attrs.with_decorations(false)
        } else if self.start_full {
            attrs.with_fullscreen(Some(fullscreen_for(el.primary_monitor(), self.exclusive_full)))
        } else {
            attrs.with_visible(false)
        };
        let window = Arc::new(el.create_window(attrs).expect("window"));
        if background {
            window.set_minimized(true);
        }
        if simple {
            self.enter_full_screen(&window);
        }
        // No text input until a text box has the keyboard (`game_about_to_wait`): on macOS a window that takes it
        // shows the system's Caps Lock badge over the city.
        window.set_ime_allowed(false);
        os::set_text_input(&window, false);
        // The manual check of B0391: one such line per run, before the first movie.
        framework::av_info!(
            "engine",
            "window {:?} created ({}x{}{})",
            window.id(),
            INITIAL.0,
            INITIAL.1,
            if self.start_full { ", full screen" } else { "" }
        );
        self.window = Some(window.clone());
        window
    }

    /// The presenter and the input on the window, and the game thread's setup (desktop size,
    /// key state) sent: the game boot (`AppStart`) goes on from here.
    fn attach_game(&mut self, window: &Arc<Window>) {
        let hud = self.fps_hud.take().unwrap_or_else(|| FpsHud::new(HudMode::Off, false));
        self.presentation = Some(present::Presentation::new(
            present::Presenter::new(window.clone()),
            hud,
            self.present_log.take(),
            self.canvas,
            window.scale_factor(),
        ));
        let sender = self.sender.take().expect("sender");
        let input = WinitInput::new(sender, INITIAL, window.scale_factor());
        if let Some(tx) = self.setup_tx.take() {
            // Where the OS has no Core Graphics the display modes come from winit (os module),
            // seeded before the game thread reads them (after this send).
            os::seed_display_modes(window);
            let s = window.scale_factor();
            let inner = window.inner_size();
            let desktop = window.current_monitor().map_or((2560, 1600), |m| {
                let sz = m.size();
                fullscreen_logical_desktop(self.start_full, (inner.width, inner.height), (sz.width, sz.height), s)
            });
            RENDER_SCALE.store(render_scale_of(window), Ordering::Release);
            let period = display_period_ms(window);
            if std::env::var_os("AVENUE_FRAME_LOG").is_some() {
                framework::av_info!("engine", "frame decoupling period {period:?} ms");
            }
            av_ui::simulator::frame_decoupling::set_display_period_ms(period);
            let gpu = self.presentation.as_ref().map(present::Presentation::gpu);
            let _ = tx.send((desktop, window_max(window, desktop, self.start_full), input.key_state(), gpu));
        }
        self.input = Some(input);
    }

    /// The intro is over (or there is none): the presenter takes the window at its current size
    /// (nothing of the game reached it while the movie layer was up) and the game thread, which
    /// booted meanwhile, enters its Run loop. Sent once.
    fn release_game(&mut self) {
        // The intro hid the OS cursor (`IntroRun::start`); the game's cursor shows from the splash on.
        if let Some(w) = self.window.as_ref() {
            w.set_cursor_visible(true);
        }
        if let (Some(w), Some(p)) = (self.window.as_ref(), self.presentation.as_mut()) {
            let sz = w.inner_size();
            p.resize(sz.width, sz.height);
            // This exists only in Avenue: live play presents on a thread of its own (`present::Presentation`), never
            // an automated or deterministic run.
            if present::present_thread_wanted(
                av_ui::simulator::frame_decoupling::display_period_ms().is_some(),
                framework::clock::deterministic(),
                std::env::var("AVENUE_PRESENT_THREAD").ok().as_deref(),
            ) {
                p.start_thread();
            }
        }
        if let Some(go) = self.go_tx.take() {
            let _ = go.send(());
        }
    }

    fn game_window_event(&mut self, event: &WindowEvent) {
        if let WindowEvent::ModifiersChanged(m) = event {
            self.modifiers = m.state();
        }
        if self.hud_hotkey(event) {
            return;
        }
        let map = self.surface_map();
        if let Some(input) = self.input.as_mut() {
            // This exists only in Avenue, for mods: the canvas events of one input event go between two
            // markers, so the
            // game thread's pump can let a mod consume them (avenue::mod_world::input).
            let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
            self.mod_input.begin(&self.quit_sender, event, scale);
            // CloseRequested posts the Quit (SDL_QUIT) to the game; the window stays up until
            // the game's Run loop returns (about_to_wait), as in the original. The cursor goes through the
            // presenter's surface map, so it hits what is drawn under it.
            let handled = if let (WindowEvent::CursorMoved { position, .. }, Some(map)) = (event, map) {
                route_cursor_moved(input, map, position.x, position.y);
                false
            } else if let WindowEvent::Ime(winit::event::Ime::Commit(text)) = event {
                send_composed_text(&self.quit_sender, text);
                true
            } else {
                input.handle(event)
            };
            self.mod_input.end(&self.quit_sender);
            if handled {
                return;
            }
        }
        match event {
            WindowEvent::Resized(sz) => {
                if let Some(p) = self.presentation.as_ref() {
                    p.resize(sz.width, sz.height);
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(w) = self.window.as_ref() {
                    RENDER_SCALE.store(render_scale_of(w), Ordering::Release);
                    update_display_period(w);
                    let sz = w.inner_size();
                    if let Some(p) = self.presentation.as_ref() {
                        p.resize(sz.width, sz.height);
                        p.set_view(self.canvas, w.scale_factor());
                    }
                }
            }
            // A move can put the window on a display with another refresh rate (a 60 Hz external screen and a
            // 120 Hz built-in one) without changing the scale.
            WindowEvent::Moved(_) => {
                if let Some(w) = self.window.as_ref() {
                    update_display_period(w);
                }
            }
            WindowEvent::RedrawRequested => self.present_now(),
            _ => {}
        }
    }

    /// Where the game's screen is on the window's surface, as the presenter draws it; `None` before the presenter
    /// exists or while its surface has no size.
    fn surface_map(&self) -> Option<present::SurfaceMap> {
        let surface = self.presentation.as_ref()?.surface_size();
        (surface.0 > 0 && surface.1 > 0).then_some(present::SurfaceMap { surface, canvas: self.canvas })
    }

    /// This exists only in Avenue: Ctrl+Shift+F ([`is_hud_hotkey`]) shows the frame-rate readout's next mode.
    /// True when the event was the hotkey's (its press, repeats or release), which the game never sees. In an
    /// automated run the readout stays off and the keys go to the game.
    fn hud_hotkey(&mut self, event: &WindowEvent) -> bool {
        let WindowEvent::KeyboardInput { event: key, .. } = event else { return false };
        let allowed = self.hud_allowed && self.presentation.is_some();
        match hud_key(&mut self.hud_key_held, key.physical_key, key.state.is_pressed(), self.modifiers, allowed) {
            HudKey::Game => false,
            HudKey::Taken => true,
            HudKey::Cycle => {
                if let Some(p) = self.presentation.as_ref() {
                    framework::av_info!("engine", "FPS HUD {}", p.with_hud(FpsHud::cycle).name());
                }
                true
            }
        }
    }

    /// The compositor's last frame into the window, then the frame-rate readout over it, and the RECT line once.
    /// With the present thread it presents the last frame again instead.
    fn present_now(&mut self) {
        let Some(p) = self.presentation.as_ref() else { return };
        p.present_now();
        self.print_rect_once();
    }

    /// `AVENUE_RECT`: the window's content rectangle in points, printed once after the first frame shown.
    fn print_rect_once(&mut self) {
        if !self.print_rect || !self.presentation.as_ref().is_some_and(present::Presentation::take_shown) {
            return;
        }
        if let Some(win) = self.window.as_ref() {
            let s = win.scale_factor();
            if let Ok(pos) = win.inner_position() {
                let sz = win.inner_size();
                avenue::write_line(
                    &mut std::io::stdout(),
                    format_args!(
                        "RECT {} {} {} {}",
                        (f64::from(pos.x) / s).round(),
                        (f64::from(pos.y) / s).round(),
                        (f64::from(sz.width) / s).round(),
                        (f64::from(sz.height) / s).round()
                    ),
                );
                self.print_rect = false;
            }
        }
    }

    /// Sets up the display for the mode the canvas chose. Windowed: the window at the mode's size, centered. Full screen: a borderless full screen window (`SDL_WINDOW_FULLSCREEN_DESKTOP`), except in a background run. Then the window is shown.
    /// A window already in the wanted state is not switched again ([`fullscreen_change`]).
    fn apply_mode(&mut self, w: u32, h: u32, full: bool) {
        let Some(win) = self.window.clone() else { return };
        let background = std::env::var_os("AVENUE_BACKGROUND").is_some();
        let s = win.scale_factor();
        self.canvas = (w, h);
        if let Some(p) = self.presentation.as_ref() {
            p.set_view(self.canvas, s);
        }
        let is_full = win.fullscreen().is_some() || self.exclusive_display.is_some();
        match fullscreen_change(is_full, full && !background) {
            Some(true) => self.enter_full_screen(&win),
            Some(false) => {
                // A captured display is given back (and the window leaves simple full screen) on the guard's drop.
                if self.exclusive_display.take().is_none() {
                    win.set_fullscreen(None);
                }
            }
            None => {}
        }
        // Full screen: the window's content as the OS gives it, the size the presenter draws the screen at. It is
        // not the monitor's: macOS puts it below a camera housing. A switch still under way sends a Resized with
        // the new size.
        let points = if full && !background {
            self.surface_map().map_or((f64::from(w), f64::from(h)), |m| m.surface_points(s))
        } else {
            let _ = win.request_inner_size(winit::dpi::LogicalSize::new(f64::from(w), f64::from(h)));
            if let Some(m) = win.current_monitor() {
                // The frame around the content (titlebar) is what the outer size has over the inner one;
                // the outer size of a window that was just asked to resize may not have caught up yet.
                let (inner, outer) = (win.inner_size(), win.outer_size());
                let chrome_h = outer.height.cast_signed() - inner.height.cast_signed();
                let chrome_w = outer.width.cast_signed() - inner.width.cast_signed();
                let win_w = (f64::from(w) * s).trunc_sat::<i32>() + chrome_w.max(0);
                let win_h = (f64::from(h) * s).trunc_sat::<i32>() + chrome_h.max(0);
                let (mp, ms) = (m.position(), m.size());
                // Where the OS reports the usable area (macOS: without the menu bar and the Dock) the
                // window is placed inside it; otherwise the whole monitor is usable.
                let (ux, uy, uw, uh) = avenue::canvas_mode::usable_rect().map_or(
                    (mp.x, mp.y, ms.width.cast_signed(), ms.height.cast_signed()),
                    |(x, y, w, h)| {
                        let p = |v: i32| (f64::from(v) * s).trunc_sat::<i32>();
                        (p(x), p(y), p(w), p(h))
                    },
                );
                let (x, y) = center_window_in_usable_rect(ux, uy, uw, uh, win_w, win_h);
                win.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
            }
            (f64::from(w), f64::from(h))
        };
        if let Some(input) = self.input.as_mut() {
            input.set_canvas_size(w, h, points);
        }
        // Shown (and focused) once: re-ordering an already shown window in would only flash it.
        if !background && win.is_visible() != Some(true) {
            win.set_visible(true);
            win.focus_window();
        }
        framework::av_info!("engine", "screen {w}x{h} ({})", if full { "full screen" } else { "windowed" });
    }

    /// Whether an exclusive full screen captures the display itself ([`simple_exclusive_wanted`]).
    fn simple_exclusive(&self, background: bool) -> bool {
        let opt_in = std::env::var("AVENUE_MACOS_SIMPLE_EXCLUSIVE").ok().is_some_and(|v| {
            let v = v.trim();
            !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"))
        });
        simple_exclusive_wanted(
            self.exclusive_full,
            opt_in,
            os::EXCLUSIVE_DISPLAY_SUPPORTED,
            framework::clock::deterministic(),
            background,
        )
    }

    /// The window full screen: over a captured display at its native mode where that is wanted and works
    /// ([`os::ExclusiveDisplay`]), else winit's full screen ([`fullscreen_for`]).
    fn enter_full_screen(&mut self, win: &Arc<Window>) {
        let background = std::env::var_os("AVENUE_BACKGROUND").is_some();
        if self.simple_exclusive(background) {
            self.exclusive_display = os::ExclusiveDisplay::enter(win);
            if let Some((w, h, hz)) = self.exclusive_display.as_ref().map(os::ExclusiveDisplay::mode) {
                framework::av_info!("engine", "exclusive full screen: {w}x{h} @ {hz} Hz over the whole display");
                return;
            }
        }
        win.set_fullscreen(Some(fullscreen_for(win.current_monitor(), self.exclusive_full)));
    }

    /// Gives a captured display back before the process ends.
    fn release_display(&mut self) {
        self.exclusive_display = None;
    }

    /// This tooling exists only in Avenue: the QA socket's mouse and key events go through the input
    /// translator as the window's own do (`qa::apply_pending_inputs`; nothing but an atomic load while
    /// the
    /// mode is off). A mouse event is marked for the mods' input hooks like a real one.
    fn apply_qa_inputs(&mut self) {
        let (Some(input), Some(window)) = (self.input.as_mut(), self.window.as_ref()) else { return };
        let scale = window.scale_factor();
        let (mod_input, sender) = (&mut self.mod_input, &self.quit_sender);
        qa::apply_pending_inputs(|event| {
            use winit::event::{DeviceId, ElementState, MouseButton};
            let winit_button = |b: &qa::Button| match b {
                qa::Button::Left => MouseButton::Left,
                qa::Button::Right => MouseButton::Right,
            };
            match event {
                qa::Input::Move(x, y) => {
                    let position = winit::dpi::LogicalPosition::new(f64::from(*x), f64::from(*y)).to_physical(scale);
                    mod_input.begin(
                        sender,
                        &WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position },
                        scale,
                    );
                    input.cursor_moved_logical(*x, *y);
                }
                qa::Input::Button { button, down } => {
                    let state = if *down { ElementState::Pressed } else { ElementState::Released };
                    let button = winit_button(button);
                    mod_input.begin(
                        sender,
                        &WindowEvent::MouseInput { device_id: DeviceId::dummy(), state, button },
                        scale,
                    );
                    input.mouse_input(button, *down);
                }
                qa::Input::Key { scancode, down, text } => input.keyboard_input(*scancode, *down, text.as_deref()),
            }
            mod_input.end(sender);
        });
    }

    fn game_about_to_wait(&mut self, el: &ActiveEventLoop) {
        while let Ok((w, h, full)) = self.mode_rx.try_recv() {
            self.apply_mode(w, h, full);
        }
        if self.game_done.load(Ordering::Acquire) {
            // The present thread ends before the window closes.
            if let Some(p) = self.presentation.as_mut() {
                p.stop();
            }
            self.release_display();
            el.exit();
            return;
        }
        // The automated quit: past `AVENUE_SECONDS`, or asked through the QA socket (`quit`, idle).
        if self.limit.is_some_and(|limit| self.started.elapsed() > limit) || qa::quit_requested() {
            let due = self.limit_sent.is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
            if due {
                self.limit_sent = Some(Instant::now());
                AUTOMATION_QUIT.store(true, Ordering::Release);
                self.quit_sender.send(CanvasEvent::Quit);
            }
        }
        self.apply_qa_inputs();
        if let Some(w) = self.window.as_ref() {
            // This exists only in Avenue: text input (input methods, dead keys, composition) only while a text box
            // has the keyboard, a game text edit or a HUD field (avenue::platform::text_input).
            if let Some(on) = self.ime_gate.update(avenue::platform::text_input::wanted()) {
                os::set_text_input(w, on);
                w.set_ime_allowed(on);
            }
            // What the game thread's Cursor asked of NSCursor (av_lib::mac_cursor): never
            // waits on the game thread (`try_lock`; busy: the next pass).
            if let Some(state) = av_lib::mac_cursor::take_platform_cursor(self.cursor_generation) {
                self.cursor_generation = state.generation;
                apply_platform_cursor(el, w, &state, &mut self.cursor_cache);
                // A cursor a mod holds captured stays hidden whatever the game shows.
                if self.mod_input.captured() {
                    w.set_cursor_visible(false);
                }
            }
            // This exists only in Avenue, for mods: the mods' cursor capture; on release the game's cursor state
            // is applied again.
            if self.mod_input.apply_capture(w) && !self.mod_input.captured() {
                let state = av_lib::mac_cursor::platform_cursor();
                self.cursor_generation = state.generation;
                apply_platform_cursor(el, w, &state, &mut self.cursor_cache);
            }
        }
        // The present thread's configure requests, and presents back on this thread if it ended.
        if let Some(p) = self.presentation.as_mut() {
            p.maintain();
        }
        // Present at most once per RunLoop pass, after mode/cursor/input handling. Clearing
        // `FRAME_WAKE_PENDING` before `present_now` ensures any frame committed concurrently sends
        // a single wakeup for the next RunLoop turn without ever losing a frame. The present thread presents
        // the frames itself; its wakeups still run this pass's checks.
        if std::mem::take(&mut self.frame_pending) {
            FRAME_WAKE_PENDING.store(false, Ordering::Release);
            if !self.presentation.as_ref().is_some_and(present::Presentation::threaded) {
                self.present_now();
            }
        }
        self.print_rect_once();
        // Frames come as FrameReady events; this wakes the loop for the checks above (the
        // mode, the end of the game, the time limit, the cursor) when no frame does.
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16)));
    }
}

/// The `NSCursor` state of `av_lib::mac_cursor` on the winit window (the agreed platform
/// divergence: winit instead of AppKit): visible at hide level 0; the system cursors as the
/// matching winit icons; a named cursor as a custom cursor of its pixels and hot spot (clamped
/// into the image: winit rejects a hot spot outside it, `NSCursor` takes any).
fn apply_platform_cursor(
    el: &ActiveEventLoop,
    w: &Window,
    state: &av_lib::mac_cursor::PlatformCursorState,
    cache: &mut CursorCache,
) {
    use av_lib::mac_cursor::{CursorShape, SystemCursor};
    use winit::window::{CursorIcon, CustomCursor};
    w.set_cursor_visible(state.hide_level == 0);
    match &state.shape {
        None => {}
        Some(CursorShape::System(c)) => {
            let icon = match c {
                SystemCursor::Arrow => CursorIcon::Default,
                SystemCursor::OperationNotAllowed => CursorIcon::NotAllowed,
                SystemCursor::IBeam => CursorIcon::Text,
                SystemCursor::Crosshair => CursorIcon::Crosshair,
                SystemCursor::PointingHand => CursorIcon::Pointer,
            };
            w.set_cursor(icon);
        }
        Some(CursorShape::Named(img)) => {
            if let Some(c) = cache.get(img) {
                w.set_cursor(c);
                return;
            }
            let (hx, hy) = img.hot_spot;
            let hx = (hx.max(0.0).trunc_sat::<u32>()).min(img.width.saturating_sub(1)).trunc::<u16>();
            let hy = (hy.max(0.0).trunc_sat::<u32>()).min(img.height.saturating_sub(1)).trunc::<u16>();
            if let Ok(src) =
                CustomCursor::from_rgba(img.to_rgba(), img.width.trunc::<u16>(), img.height.trunc::<u16>(), hx, hy)
            {
                let c = el.create_custom_cursor(src);
                cache.insert(img, c.clone());
                w.set_cursor(c);
            }
        }
    }
}

/// The winit custom cursors made so far, keyed by a hash of the image (pixels, size, hot spot);
/// a hit is confirmed by comparing the image itself. The game loads a few dozen cursors at most;
/// past [`CursorCache::MAX`] entries the cache starts over.
#[derive(Default)]
struct CursorCache {
    entries: Vec<(u64, std::sync::Arc<av_lib::mac_cursor::CursorImage>, winit::window::CustomCursor)>,
}

impl CursorCache {
    const MAX: usize = 64;

    fn key(img: &av_lib::mac_cursor::CursorImage) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (img.width, img.height, img.bytes_per_row, img.hot_spot.0.to_bits(), img.hot_spot.1.to_bits()).hash(&mut h);
        img.bgra.hash(&mut h);
        h.finish()
    }

    fn get(&self, img: &std::sync::Arc<av_lib::mac_cursor::CursorImage>) -> Option<winit::window::CustomCursor> {
        let k = Self::key(img);
        self.entries
            .iter()
            .find(|(ek, ei, _)| *ek == k && (std::sync::Arc::ptr_eq(ei, img) || **ei == **img))
            .map(|(_, _, c)| c.clone())
    }

    fn insert(&mut self, img: &std::sync::Arc<av_lib::mac_cursor::CursorImage>, c: winit::window::CustomCursor) {
        if self.entries.len() >= Self::MAX {
            self.entries.clear();
        }
        self.entries.push((Self::key(img), img.clone(), c));
    }
}

/// After the services of each tick (the graphic system's Draw had the window manager plot):
/// the screen goes to the compositor (`avenue::platform::frame`) and the window is told.
struct PresentTick {
    gs: Rc<av_win::graphic_bind::GGraphicSystem>,
    driver: Rc<graphic::wgpu_driver::FrontDriver>,
    proxy: winit::event_loop::EventLoopProxy<FrameReady>,
    shot: Option<String>,
    splash_shot: Option<String>,
    win: Rc<avenue::WinApp>,
    frames: Cell<u32>,
    region_frames: Cell<u32>,
    /// `AVENUE_ENTER_CITY=<index>`: the region screen's city (`PutCitiesInView` order) to enter.
    enter_city: Option<usize>,
    /// `AVENUE_SHOT_CITY=<png>` and the frame (`AVENUE_SHOT_CITY_FRAME`, default 30).
    city_shot: Option<String>,
    city_shot_frame: u32,
    city_frames: Cell<u32>,
    /// `AVENUE_CITY_INPUT=<steps>`: synthetic input on the city view (`city_input.rs`).
    city_input: Option<city_input::CityInput>,
    /// The render scale applied to the driver.
    scale: Cell<u32>,
    /// `AVENUE_FRAME_LOG`: the frames' tick-to-tick times and this tick's own time, in ms,
    /// summarized every `FRAME_LOG_EVERY` frames and at each screenshot.
    frame_log: Option<std::cell::RefCell<FrameLog>>,
    /// Timestamp of the previous `PresentTick::on_tick`, for `av_mods::site::frame(dt)`.
    last_mod_frame: Cell<Option<Instant>>,
    /// The game thread's CPU time at the previous tick, while the frame-rate readout's advanced panel shows
    /// (`avenue::platform::fps_hud`); `None` otherwise.
    hud_cpu: Cell<Option<Duration>>,
    /// A sender into the game's event queue (the QA mode's camera gestures).
    sender: CanvasEventSender,
    /// `AVENUE_QA_SOCKET`: the interactive QA mode (`qa.rs`), `None` when off.
    qa: Option<qa::Qa>,
}

/// Frames per `AVENUE_FRAME_LOG` summary.
const FRAME_LOG_EVERY: usize = 600;

#[derive(Default)]
struct FrameLog {
    last: Option<Instant>,
    intervals: Vec<f64>,
    ticks: Vec<f64>,
    waits: Vec<f64>,
}

impl FrameLog {
    /// One `frame-log` line of the game thread: the frame interval (fps, p50, p99, max), this
    /// tick's own time (the screen's commit included), the time waiting for the window to take
    /// the previous frame, the frame path's stage / commit costs and the UI upload per frame.
    fn report(&mut self, scale: u32, label: &str) {
        let t = avenue::platform::frame::take_times();
        let mut v = std::mem::take(&mut self.intervals);
        let mut ticks = std::mem::take(&mut self.ticks);
        let mut waits = std::mem::take(&mut self.waits);
        if v.is_empty() {
            return;
        }
        let n = v.len();
        let (p50, p99, max, mean) = avenue::platform::frame::percentiles(&mut v);
        let (tp50, tp99, _, _) = avenue::platform::frame::percentiles(&mut ticks);
        let (wp50, wp99, _, _) = avenue::platform::frame::percentiles(&mut waits);
        // This exists only in Avenue: the render thread (AVENUE_RENDER_THREAD=1), busy ms per frame
        // and frames queued.
        let render = graphic::wgpu_driver::render_thread_stats().map_or(String::new(), |(busy, depth)| {
            format!(
                "; render-thread busy {:.3} ms/frame, queue {depth}",
                busy.as_secs_f64() * 1000.0 / n.to_f64_lossy()
            )
        });
        let per = |d: Duration, k: u32| if k == 0 { 0.0 } else { d.as_secs_f64() * 1000.0 / f64::from(k) };
        // This exists only in Avenue: the frame phases, ms per frame (total ns over the frames) and
        // span count.
        let phases = framework::perf::take()
            .iter()
            .zip(framework::perf::NAMES)
            .map(|(&(ns, k), name)| {
                // sim-slice: the span is per pass, so the figure is the sum of all passes per frame.
                let name = if name == "sim-slice" { "sim-slice (per frame, sum of passes; xN = passes)" } else { name };
                format!("{name} {:.3} ms x{k}", ns.to_f64_lossy() / 1e6 / n.to_f64_lossy())
            })
            .collect::<Vec<_>>()
            .join(", ");
        // This exists only in Avenue: the windows whose paint ran, most painted first (a count of
        // ~frames means the window repaints every frame), top 24.
        let paints = framework::perf::take_paints();
        if !paints.is_empty() {
            let list = paints
                .iter()
                .take(24)
                .map(|&(id, a, k)| format!("0x{id:x}@{},{},{},{} x{k}", a[0], a[1], a[2], a[3]))
                .collect::<Vec<_>>()
                .join("; ");
            avenue::platform::frame::frame_log_line(&format!(
                "avenue: frame-log paints [{label}] frames {n} windows {} total {}: {list}",
                paints.len(),
                paints.iter().map(|p| p.2).sum::<u32>()
            ));
        }
        // This exists only in Avenue: the time the mods' hook sites took, ms per frame, and how many
        // calls passed the subscription mask (timed only in a live run with the frame log on).
        let (mod_ns, mod_calls) = av_mods::site::take_time();
        // Which frame cap this run measures (B0417): the original's or the decoupled period.
        let mode = av_ui::simulator::frame_decoupling::display_period_ms()
            .map_or_else(|| "cap original 30/20/15 fps by speed".to_owned(), |p| format!("decoupled period {p} ms"));
        avenue::platform::frame::frame_log_line(&format!(
            "avenue: frame-log game [{label}] {mode} scale {scale} frames {n} fps {:.1} interval p50 {p50:.2} p99 {p99:.2} max {max:.2} ms; tick p50 {tp50:.2} p99 {tp99:.2} ms; pacing-wait p50 {wp50:.2} p99 {wp99:.2} ms; stage {:.3} ms x{}; commit {:.3} ms x{}; ui {:.0} KB/frame{}; mods {:.3} ms x{}; phases {}",
            1000.0 / mean.max(1e-9),
            per(t.stage, t.stages),
            t.stages,
            per(t.commit, t.commits),
            t.commits,
            t.ui_bytes.to_f64_lossy() / 1024.0 / f64::from(t.commits.max(1)),
            render,
            mod_ns.to_f64_lossy() / 1e6 / n.to_f64_lossy(),
            mod_calls,
            phases
        ));
    }
}

impl PresentTick {
    /// Two `OnMouseDownL` at the city's screen center: the first shows the signpost, the
    /// second (within the double-click time) is the launch command (WinRegionScreen
    /// `OnMouseDownL` :1545), after a hover that selects it. A developer hook: the events skip
    /// the event queue.
    fn click_city_twice(&self, index: usize) {
        let Some(screen) = self.win.current_screen.borrow().clone() else { return };
        let Some(rs) = av_ui::win_region_screen::WinRegionScreen::concrete(&screen) else {
            return;
        };
        if std::env::var_os("AVENUE_DUMP_WINS").is_some() {
            fn dump(w: &av_win::win::WinRef, d: usize, ox: i32, oy: i32) {
                let (x, y) = (ox + w.get_l(), oy + w.get_t());
                if x < 120 && y < 100 {
                    avenue::log_line!(
                        "avenue: win {:indent$}{:#010x} {} ({x},{y},{}x{}) vis={}",
                        "",
                        w.get_id(),
                        std::any::type_name_of_val(&**w),
                        w.get_w(),
                        w.get_h(),
                        w.is_visible(),
                        indent = d * 2
                    );
                }
                for c in w.win().children().iter() {
                    dump(c, d + 1, x, y);
                }
            }
            dump(&screen, 0, 0, 0);
        }
        // The list, to pick an index: PutCitiesInView order, screen rect, name if founded.
        if std::env::var_os("AVENUE_LIST_CITIES").is_some() {
            let view = rs.region_view.borrow().clone();
            for (i, c) in rs.cities.borrow().iter().enumerate() {
                let r = view.as_ref().map(|v| v.get_region_screen_rect(c));
                let (x, y) = ((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32) as u32).cast_signed());
                let rc = rs.get_or_create_regional_city(x, y, i32::from(c.byte_18), false);
                let name = rc.map(|r| {
                    let (mut s, mut p) =
                        (framework::string::EngineString::new(), framework::string::EngineString::new());
                    r.get_city_name(&mut s);
                    r.get_city_save_file_path(&mut p);
                    (
                        s.as_str().to_string(),
                        r.get_established(),
                        p.as_str().rsplit('/').next().unwrap_or("").to_string(),
                    )
                });
                // Plain stderr on purpose: tools/e2e_perf_gate.py matches this exact line.
                avenue::log_line!(
                    "avenue: city {i} at ({x}, {y}) size {} rect {:?} {:?}",
                    c.byte_18,
                    r.map(|r| (r.l, r.t, r.r, r.b)),
                    name
                );
            }
        }
        // The on-screen point of the city's rect nearest its center where GetCityAtPoint hits
        // this city (the rect center can be off screen or on a neighbour's tile).
        let (sw, sh) = (rs.get_w(), rs.get_h());
        let point = rs.cities.borrow().get(index).cloned().zip(rs.region_view.borrow().clone()).and_then(|(c, v)| {
            let r = v.get_region_screen_rect(&c);
            let (cx, cy) = (i32::midpoint(r.l, r.r), i32::midpoint(r.t, r.b));
            let mut best: Option<(i64, i32, i32)> = None;
            for y in (r.t.max(0)..r.b.min(sh)).step_by(4) {
                for x in (r.l.max(0)..r.r.min(sw)).step_by(4) {
                    if !v.get_city_at_point(x, y).is_some_and(|h| Rc::ptr_eq(&h, &c)) {
                        continue;
                    }
                    let d = i64::from(x - cx).pow(2) + i64::from(y - cy).pow(2);
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, x, y));
                    }
                }
            }
            best.map(|(_, x, y)| (x, y))
        });
        let Some((x, y)) = point else {
            framework::av_error!("engine", "AVENUE_ENTER_CITY={index}: no such city");
            return;
        };
        // Plain stderr on purpose: tools/e2e_perf_gate.py matches this exact line.
        avenue::log_line!("avenue: entering city {index} at ({x}, {y})");
        // The hover selects (OnMouseMove -> SelectCity), then the two clicks.
        av_win::win::WinInterface::on_mouse_move(&*rs, x, y, 0);
        av_win::win::WinInterface::on_mouse_down_l(&*rs, x, y, 0);
        let selected = rs.region_view.borrow().as_ref().and_then(|v| v.get_selected_city()).is_some();
        let view = rs.region_view.borrow().clone();
        let same = view.as_ref().is_some_and(|v| match (v.get_city_at_point(x, y), v.get_selected_city()) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a, &b),
            _ => false,
        });
        let dbl = av_win::services::wcm().map(|w| w.get_double_click_time_milliseconds());
        framework::av_debug!(
            "engine",
            "first click: selected={selected} signpost={} same={same} dbl={dbl:?} elapsed={}",
            rs.signpost_active(),
            rs.timers[1].borrow().get_elapsed_time()
        );
        av_win::win::WinInterface::on_mouse_down_l(&*rs, x, y, 0);
    }
}

impl Service for PresentTick {
    fn service_id(&self) -> u32 {
        0x0DE0_0002
    }
    fn set_service_id(&self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        0
    }
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        true
    }
    fn set_service_running(&self, _running: bool) {}
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn on_tick(&self, _n: u32) -> bool {
        use avenue::platform::frame;
        let tick_start = Instant::now();
        // This exists only in Avenue, for mods: drain live control/watcher events and run
        // frame-rate hooks even
        // while the city simulation is paused. Zero-cost when no mod session is active.
        let mod_dt = self
            .last_mod_frame
            .replace(Some(tick_start))
            .map_or(0.0, |prev| tick_start.saturating_duration_since(prev).as_secs_f32().min(0.25));
        av_mods::site::frame(mod_dt);
        // This exists only in Avenue, for mods: held keys, cursor capture, settings files and
        // toasts of the mods.
        avenue::mod_world::frame_services();
        // This exists only in Avenue, for mods: the running mods' WGSL reaches the driver only when it changed
        // (a load, an unload, a reload, a saved `.wgsl`); then the free camera animation steps and the mod shaders'
        // frame block is written.
        avenue::mod_world::sync_mod_shaders(&self.driver);
        avenue::mod_world::free_camera_frame(&self.driver, mod_dt);
        // HiDPI (avenue::platform::frame): the 3D at the window's scale factor, followed when
        // the window moves to a display of another one.
        let want = RENDER_SCALE.load(Ordering::Acquire).max(1);
        if want != self.scale.get() {
            self.driver.set_render_scale(want);
            self.scale.set(want);
            framework::av_info!("engine", "the 3D at {want}x the screen's pixels");
        }
        let city_now = ctx().try_view3d().is_some();
        // This exists only in Avenue: the HTML HUD (`AVENUE_HTML_UI`), painted and handed to the compositor
        // before the commit. One flag read when it is off.
        #[cfg(feature = "blitz-ui")]
        avenue::ui_bridge::frame(self.scale.get(), mod_dt);
        // This exists only in Avenue: whether a game text edit has the keyboard, for the window's text input.
        avenue::platform::text_input::poll_classic_focus();
        let seq = frame::commit(&self.gs, city_now);
        if !FRAME_WAKE_PENDING.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(FrameReady);
        }
        let (pw, ph) = self.gs.physical_size();
        let wrote_shot = Cell::new(false);
        let shot_name = std::cell::RefCell::new(String::new());
        // Every shot (planned, a city-input step, a Lua `shot`) is the game's logical screen as
        // the window shows it, through the one readback of avenue::platform::frame::shot.
        let write_png = |path: &str| {
            wrote_shot.set(true);
            *shot_name.borrow_mut() = path.rsplit('/').next().unwrap_or(path).to_string();
            write_png(path, pw, ph, &frame::shot(&self.gs, self.scale.get()));
        };
        let region = self
            .win
            .current_screen
            .borrow()
            .as_ref()
            .is_some_and(|s| s.get_id() == av_ui::win_region_screen::REGION_SCREEN_ID);
        let f = self.frames.get() + 1;
        self.frames.set(f);
        if f == 10
            && !region
            && let Some(path) = &self.splash_shot
        {
            write_png(path);
        }
        if region {
            let n = self.region_frames.get() + 1;
            self.region_frames.set(n);
            if n == 10 {
                framework::av_info!("engine", "region screen up");
                if let Some(path) = &self.shot {
                    write_png(path);
                }
                if let Some(i) = self.enter_city {
                    self.click_city_twice(i);
                }
            }
        }
        if !region && city_now {
            let n = self.city_frames.get() + 1;
            self.city_frames.set(n);
            if n == 1 {
                // Plain stderr on purpose: tools/e2e_perf_gate.py matches this exact line.
                avenue::log_line!("avenue: city view up");
            }
            if n == self.city_shot_frame
                && let Some(path) = &self.city_shot
            {
                write_png(path);
                framework::av_info!("engine", "city shot {path} ({pw}x{ph}, frame {n})");
            }
            if let Some(path) = self.city_input.as_ref().and_then(|ci| ci.on_frame(n)) {
                write_png(&path);
            }
        }
        if let Some(path) = avenue::shot_hook::take_shot() {
            write_png(&path.to_string_lossy());
        }
        // This tooling exists only in Avenue: the QA socket's commands, a step a frame, on the frame
        // just
        // committed.
        if let Some(qa) = &self.qa {
            qa.on_frame(self);
        }
        // Frame pacing (port-only): the next frame starts once the window took the one before
        // this (one frame in flight); the presenter's Mailbox/Immediate mode sets the rate.
        // Live play (the decoupled display period is set) allows two frames in flight, three with the present
        // thread, so a short hiccup of the window does not stall the game thread; automated and deterministic
        // runs (period unset, `display_period_ms`) keep one, the cadence their scenarios were recorded with.
        let wait_start = Instant::now();
        if let (Some(seq), Some(c)) = (seq, frame::compositor()) {
            let behind = present::pacing_behind(
                av_ui::simulator::frame_decoupling::display_period_ms().is_some(),
                present::present_thread_running(),
                framework::clock::deterministic(),
            );
            c.wait_shown(seq, behind, Duration::from_millis(250));
        }
        let waited = wait_start.elapsed();
        // Feeds the live simulation slice: it is sized from the frame's real cost (the pacing wait is slack).
        av_ui::simulator::frame_decoupling::note_pacing_wait_ms(waited.as_millis().min(u128::from(u32::MAX)) as u32);
        // This exists only in Avenue: the frame-rate readout's advanced panel shows the game thread's CPU time per
        // frame (the whole loop from one tick to the next: services, simulation, drawing) and its pacing wait. One
        // relaxed load per frame while the panel is not shown.
        if avenue::platform::fps_hud::game_stats_wanted() {
            let now = avenue::platform::fps_hud::thread_cpu_time();
            if let (Some(before), Some(now)) = (self.hud_cpu.get(), now) {
                avenue::platform::fps_hud::note_game_frame(now.saturating_sub(before), waited);
            }
            self.hud_cpu.set(now);
        } else if self.hud_cpu.get().is_some() {
            self.hud_cpu.set(None);
        }
        if let Some(log) = &self.frame_log {
            let mut l = log.borrow_mut();
            // Intervals between tick starts; a tick that wrote a screenshot is left out (and
            // the interval after it), the PNG encoding is not a frame's cost.
            if let Some(prev) = l.last {
                let dt_ms = (tick_start - prev).as_secs_f64() * 1000.0;
                l.intervals.push(dt_ms);
                if dt_ms > 25.0 && !wrote_shot.get() {
                    let tick_ms = (wait_start - tick_start).as_secs_f64() * 1000.0;
                    let wait_ms = waited.as_secs_f64() * 1000.0;
                    avenue::platform::frame::frame_log_line(&format!(
                        "avenue: frame-spike {dt_ms:.1} ms (present-tick {tick_ms:.1} ms, wait {wait_ms:.1} ms)"
                    ));
                }
            }
            if !wrote_shot.get() {
                l.ticks.push((wait_start - tick_start).as_secs_f64() * 1000.0);
                l.waits.push(waited.as_secs_f64() * 1000.0);
            }
            l.last = (!wrote_shot.get()).then_some(tick_start);
            // A summary at each screenshot (AVENUE_CITY_INPUT_SHOT steps, Lua `shot`s: the
            // frames since the previous one), else every FRAME_LOG_EVERY frames.
            if wrote_shot.get() || l.intervals.len() >= FRAME_LOG_EVERY {
                l.report(self.scale.get(), &shot_name.borrow());
            }
        }
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        true
    }
}

fn write_png(path: &str, w: u32, h: u32, rgba: &[u8]) {
    let Ok(f) = std::fs::File::create(path) else { return };
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    if let Ok(mut wr) = enc.write_header() {
        let _ = wr.write_image_data(rgba);
    }
}

/// Whether the loop may yield at the display's period ([`display_period_ms`]): never in vanilla mode (the original's
/// 30/20/15 fps cap), in an automated run unless it asks for it (`forced`), with `original_cap`, or in a
/// `deterministic` run (`framework::clock::deterministic`), whatever `forced` says.
fn frame_decoupling_allowed(automated: bool, forced: bool, original_cap: bool, deterministic: bool) -> bool {
    !framework::vanilla::vanilla() && !(automated && !forced) && !original_cap && !deterministic
}

/// Frame period the simulator's loop yields at (`av_ui::simulator::frame_decoupling`). `AVENUE_MAX_FPS=n` gives 1000/n ms. Otherwise it is the window's display refresh (60 Hz when unknown).
/// `AVENUE_MAX_FPS=0` (or `uncapped`), or `AVENUE_VSYNC=0` with no numeric cap, removes the cap. `None` keeps the 30/20/15 fps cap per sim speed. That happens with `AVENUE_ORIGINAL_FPS_CAP=1`, in every automated run (`AVENUE_BACKGROUND`/`AVENUE_AUTOMATED`), whose cadence the scenarios and saves are checked against, and in every deterministic run.
fn display_period_ms(window: &Window) -> Option<u32> {
    // `AVENUE_FPS_DECOUPLE=1` turns it on in an automated run too (to measure it hidden).
    let forced = std::env::var("AVENUE_FPS_DECOUPLE").is_ok_and(|v| v == "1");
    if !frame_decoupling_allowed(
        avenue::platform::automated_run(),
        forced,
        std::env::var("AVENUE_ORIGINAL_FPS_CAP").is_ok_and(|v| v == "1"),
        framework::clock::deterministic(),
    ) {
        return None;
    }
    let monitor_hz_milli = window.current_monitor().and_then(|m| m.refresh_rate_millihertz());
    Some(frame_period_ms(
        std::env::var("AVENUE_MAX_FPS").ok().as_deref(),
        std::env::var("AVENUE_VSYNC").ok().as_deref(),
        monitor_hz_milli,
    ))
}

/// The frame period in ms the simulator's loop yields at: `AVENUE_MAX_FPS=n` gives 1000/n,
/// `0`, `off`, `none`, `unlimited` or `uncapped` ([`present::max_fps_uncapped`]) the shortest period
/// (1 ms: the loop is paced by the presenter alone), and
/// otherwise the display's refresh (60 Hz when unknown), so a 120 Hz ProMotion screen is not capped
/// below its rate. VSync switched off (`AVENUE_VSYNC=0`, `vsync`) with no numeric cap is uncapped too: the
/// simulation slice fills each frame up to the period, so the display's refresh would still hold the loop there.
fn frame_period_ms(max_fps: Option<&str>, vsync: Option<&str>, monitor_hz_milli: Option<u32>) -> u32 {
    let hz_milli = match max_fps.map(str::trim) {
        Some(v) if present::max_fps_uncapped(v) => return 1,
        Some(v) => v.parse::<u32>().ok().filter(|&n| n > 0).map(|n| n.saturating_mul(1000)),
        None => None,
    };
    if hz_milli.is_none() && vsync.map(str::trim) == Some("0") {
        return 1;
    }
    let hz_milli = hz_milli.or(monitor_hz_milli.filter(|&mhz| mhz > 0)).unwrap_or(60_000);
    (1_000_000 / hz_milli).max(1)
}

/// This exists only in Avenue (B0417): the frame period follows the display the window is on now
/// ([`display_period_ms`]), after a move or a scale change took it to another monitor. Only a changed
/// period is stored (and logged with `AVENUE_FRAME_LOG`); automated runs keep `None` (the original's cap).
fn update_display_period(window: &Window) {
    let period = display_period_ms(window);
    if period == av_ui::simulator::frame_decoupling::display_period_ms() {
        return;
    }
    if std::env::var_os("AVENUE_FRAME_LOG").is_some() {
        framework::av_info!("engine", "frame decoupling period {period:?} ms (display changed)");
    }
    av_ui::simulator::frame_decoupling::set_display_period_ms(period);
}

/// The desktop size in points the game is given: on a full-screen start, the window's inner size once it fills the
/// monitor's width (a notched panel's full screen stops below the notch, so it is shorter than the monitor);
/// otherwise, or while the inner size is unknown or still that of the window before the full-screen transition, the
/// monitor's size. Sizes in pixels, divided by the window's `scale`.
fn fullscreen_logical_desktop(
    start_full: bool,
    inner_px: (u32, u32),
    monitor_px: (u32, u32),
    scale: f64,
) -> (u32, u32) {
    let below_notch =
        start_full && inner_px.0 > 0 && inner_px.1 > 0 && inner_px.0 == monitor_px.0 && inner_px.1 <= monitor_px.1;
    let px = if below_notch { inner_px } else { monitor_px };
    ((f64::from(px.0) / scale).trunc_sat::<u32>(), (f64::from(px.1) / scale).trunc_sat::<u32>())
}

/// `NCT_GetWindowMaxSizes` as `NCT_NewIntroMovieSequence` leaves it (`avenue::canvas_mode::`
/// `window_max_sizes)`: the main display's usable bounds minus the borders of the window (none
/// for the full screen one, `-f`). Port: the borders are measured on the game window (the
/// original measures its intro window, of the same style); without usable bounds, the desktop.
/// `full`: the run starts full screen ([`startup_full_screen`]), the intro window's style (read
/// from that decision, not from the window, which may still be in its full screen transition).
fn window_max(window: &Window, desktop: (u32, u32), full: bool) -> (i32, i32) {
    use avenue::canvas_mode::{Borders, window_max_sizes};
    let s = window.scale_factor();
    let (o, i) = (window.outer_size(), window.inner_size());
    let b = if full {
        Borders::default()
    } else {
        // macOS: a title bar on top, no side or bottom borders (SDL's Cocoa
        // GetWindowBordersSize compares the frame with the content rect the same way).
        let lr = (f64::from(o.width.saturating_sub(i.width)) / s).round().trunc_sat::<i32>();
        Borders {
            top: (f64::from(o.height.saturating_sub(i.height)) / s).round().trunc_sat::<i32>(),
            left: lr / 2,
            bottom: 0,
            right: lr - lr / 2,
        }
    };
    let usable = avenue::os::usable_bounds().unwrap_or((desktop.0.cast_signed(), desktop.1.cast_signed()));
    window_max_sizes(usable, b)
}

/// Mac quit request. When the app's state is not 0 (read through the app service), the quit goes through the command server as `QuitGame` with two null parameter sets (the 3D view asks for RequestQuit(true, false)). Otherwise the framework's Quit(0) runs.
fn mac_request_quit(fw: &Framework) {
    if let Some(app) = ctx().try_sc4()
        && app.get_app_state() != 0
    {
        if let Some(cs) = ctx().try_command_server() {
            cs.execute_command_params(0x6a935e3c, None, None);
        }
        return;
    }
    fw.quit(0);
}

/// The game thread: sInit, then the framework's Run loop.
fn game(
    proxy: winit::event_loop::EventLoopProxy<FrameReady>,
    sender_tx: &std::sync::mpsc::Sender<CanvasEventSender>,
    setup_rx: &std::sync::mpsc::Receiver<Setup>,
    mode_tx: std::sync::mpsc::Sender<(u32, u32, bool)>,
    go_rx: &std::sync::mpsc::Receiver<()>,
) {
    let (queue, sender) = WinEventQueue::new();
    // This exists only in Avenue: a sender for avenue::test_hooks (the av_test build's synthetic
    // input).
    let hook_sender = sender.clone();
    sender_tx.send(sender).unwrap();
    let (desktop, window_max, key_state, gpu) =
        setup_rx.recv().unwrap_or(((2560, 1600), (2560, 1500), av_win::winit_input::MacKeyState::default(), None));

    let fw = Framework::new();
    let app = avenue::Application::new("SimCity 4");
    fw.set_application(app.clone());
    // Window on the Graphic draw path. The window and control managers are added to this framework on start.
    // The Mac cursor functions are installed before the window manager's Init, so the cursor manager's initial arrow set reaches the platform cursor.
    av_lib::view_input_control::install_cursor_platform();
    // Run's prologue: windowed, with a hardware cursor shown.
    fw.set_run_show_cursor(Some(Rc::new(av_lib::mac_cursor::run_show_cursor)));
    let (wm, gs) = av_win::graphic_bind::setup(INITIAL.0, INITIAL.1).expect("Graphic draw system");
    wm.keyboard().set_key_state_source(Some(Rc::new(key_state.clone())));
    // The text edit's key-state query reads SDL's modifier and mouse state.
    {
        let (m, b) = (key_state.clone(), key_state.clone());
        av_win::controls::text_edit::set_sdl_mod_state_hook(Some(Rc::new(move || m.sdl_mod_state())));
        av_win::controls::text_edit::set_sdl_mouse_state_hook(Some(Rc::new(move || b.sdl_mouse_state())));
    }
    // The city-scroll input's async key-state query reads the same SDL state.
    avenue::view_input_control_city_scroll::set_key_state_source(Some(Rc::new(key_state.clone())));
    // This exists only in Avenue, for pacing: the loop no longer waits a fixed 15 ms for events;
    // the frame path paces it on the window (PresentTick: one frame in flight). Automated
    // background runs (AVENUE_BACKGROUND, a minimized window that presents nothing) keep the 15 ms
    // of before, and AVENUE_MAX_FPS=n caps the loop at n frames a second.
    let pace = match std::env::var("AVENUE_MAX_FPS").ok().and_then(|v| v.parse::<u32>().ok()).filter(|&n| n > 0) {
        Some(n) => Duration::from_secs_f64(1.0 / f64::from(n)),
        None if std::env::var_os("AVENUE_BACKGROUND").is_some() || framework::vanilla::vanilla() => {
            Duration::from_millis(15)
        }
        None => Duration::ZERO,
    };
    queue.wait.set(pace);
    queue.set_canvas_rect(framework::math::Rect::new(0, 0, INITIAL.0.cast_signed(), INITIAL.1.cast_signed()));
    wm.set_canvas(Some(queue.clone()));
    // The game's event pump, with the mods' MouseInput / Key hooks deciding the marked input first
    // (port-only, avenue::mod_world::input; the same pump turn without a running mod).
    avenue::mod_world::install_event_pump(&fw, &queue);
    // Mac trackpad gestures: pan / zoom / rotate the city view (not in the original).
    if !framework::vanilla::vanilla() {
        avenue::trackpad::install();
    }
    {
        let wm2 = wm.clone();
        let fw2 = Rc::downgrade(&fw);
        queue.set_quit_handler(Some(Box::new(move || {
            let automated = AUTOMATION_QUIT.load(Ordering::Acquire);
            // This exists only in Avenue (AVENUE_SECONDS, B0448): an automated quit ends every
            // nested modal dialog
            // (bounded at 16, stopping if one does not go away), not just the top one.
            let mut ended_any = false;
            // A question the HTML HUD hosts stands where a modal dialog would: an automated quit ends it too.
            if automated && av_win::question::end_all(0) > 0 {
                ended_any = true;
            }
            for _ in 0..if automated { 16 } else { 1 } {
                let Some(m) = wm2.get_modal_win() else { break };
                wm2.end_modal(&m, 0);
                ended_any = true;
                if wm2.get_modal_win().is_some_and(|n| Rc::ptr_eq(&n, &m)) {
                    break;
                }
            }
            if ended_any {
                // Under `AVENUE_SECONDS`, quitting from inside the modal loop closed the city under the dialog's caller, so the region's edge reconciliation then ran with no neighbors service. The dialog is closed first, and the timer's next quit, a second later, quits outside it.
                if automated {
                    return;
                }
            }
            let Some(fw) = fw2.upgrade() else { return };
            if automated {
                // Under `AVENUE_SECONDS`, `RequestQuit(false, false)` with a city open posts a quit that closes the city. Without a city, the framework's Quit(0) is used.
                match ctx().try_sc4() {
                    Some(app) if app.get_app_state() != 0 => {
                        app.request_quit(false, false);
                    }
                    _ => fw.quit(0),
                }
                return;
            }
            mac_request_quit(&fw);
        })));
    }
    // The four sizes offered by the video options' resolution buttons, and their captions, come from the display's modes (they used to read an empty list).
    let lists = avenue::mac_display_modes::display_lists();
    let natives: Vec<(u32, u32)> =
        lists.natives.iter().map(|r| (r.width.cast_unsigned(), r.height.cast_unsigned())).collect();
    avenue::sl::set_native_resolutions(natives.iter().map(|&(w, h)| (w.cast_signed(), h.cast_signed())).collect());
    avenue::platform::set_display(Some(Rc::new(avenue::platform::FixedDisplay {
        current: (desktop.0, desktop.1, 32),
        window_max,
        natives: natives.clone(),
    })));
    // The video modes the driver counts: `MacDisplay`'s resolutions and the largest window.
    let mut modes: Vec<(u32, u32, u32)> = lists
        .resolutions
        .iter()
        .map(|r| (r.width.cast_unsigned(), r.height.cast_unsigned(), r.depth.cast_unsigned()))
        .collect();
    // This exists only in Avenue (live play): the display's logical size is the startup resolution
    // (`with_native_resolution`); its full screen mode must be one the driver lists.
    let native = live_native_resolution(desktop);
    if let Some((w, h)) = native {
        avenue::canvas_mode::ensure_display_mode(&mut modes, w, h);
        framework::av_info!("engine", "native startup resolution {w}x{h} (AVENUE_CLASSIC_RES=1 or -r to override)");
    }
    // The driver draws on the presenter's device (avenue::platform::frame): its frame goes to
    // the window as a texture. Without a presenter (none was made) a device of its own.
    let max = (window_max.0.cast_unsigned(), window_max.1.cast_unsigned());
    let driver = match &gpu {
        Some((g, _)) => graphic::wgpu_driver::FrontDriver::new_backend_shared_display_ready(g, modes, max),
        None => graphic::wgpu_driver::FrontDriver::new_backend_headless_display_ready(modes, max).expect("wgpu driver"),
    };
    avenue::platform::add_gdriver(driver.clone());
    // GPU Retained Static Scene: lets Free 3D and Orthographic cameras replay the static city
    // directly from VRAM on orbit/tilt/smooth-zoom instead of re-walking models on CPU.
    avenue::render_3d::set_port_static_scene_driver(Some(driver.clone()));
    // The Mac build's Render3D makes its backing store FBO on the GL context (see
    // avenue::platform::WgpuBackingStore); the wgpu context does it here.
    avenue::platform::install_backing_store(driver.clone());
    // The GUI screen's half of the backing store (the region canvas lives there; see UiBackingStore).
    avenue::platform::install_ui_backing_store(Some(gs.clone()));
    // HiDPI, always (avenue::platform::frame): the 3D at the window's scale factor.
    let scale = RENDER_SCALE.load(Ordering::Acquire).max(1);
    driver.set_render_scale(scale);
    // HD Model LOD on all live screens (zoom + 1, clamped to Zoom 5) so buildings stay sharp
    // on both Retina and 1x monitors, and Zoom 4 <-> 5 share identical Zoom 5 models (zero swap).
    // Opt out with AVENUE_ORIGINAL_LOD=1; always off in automated/deterministic runs.
    let hd_lod = !framework::vanilla::vanilla()
        && !avenue::platform::automated_run()
        && std::env::var("AVENUE_ORIGINAL_LOD").as_deref() != Ok("1");
    avenue::model_maker::set_port_retina_lod(hd_lod);
    // Port plumbing (avenue::res::async_reader): in live play the model loader's pre-decode worker reads and
    // decompresses DBPF records off the game thread, and the game thread's reads hit what it decompressed. Before
    // `s_init`, so every packed file the boot opens publishes its index. Never in automated or deterministic runs:
    // those stay single-threaded.
    avenue::res::install_async_reader(!avenue::platform::automated_run() && !framework::clock::deterministic());
    // The game's reads of the last frame (an album photo, TakeSnapshotToFile) at a Retina
    // scale: the city view drawn again at scale 1 (Render3D's full redraw), so the bytes are
    // the original's (owner decision 2026-11-20; graphic's WgpuDriver::set_readback_redraw).
    driver.set_readback_redraw(Some(Rc::new(|| {
        if let Some(r) = ctx().try_view3d().and_then(|v| v.get_renderer()) {
            r.force_full_redraw();
            r.draw();
        }
    })));
    framework::av_info!("engine", "the 3D at {scale}x the screen's pixels");
    // The GPU frame path: av_win's screen is the UI layer, composited over the 3D.
    if let Some((_, comp)) = &gpu {
        gs.set_alpha_layer(true);
        avenue::platform::frame::install(Some(comp.clone()));
        // The load screen repaints while the city loads, and the present tick does not run then. Each repaint goes to the window's UI layer and wakes the main thread to present it (`av_ui::progress_screen::PresentHook`).
        let proxy = proxy.clone();
        av_ui::progress_screen::set_present_hook(Some(Rc::new(move |bgra: &[u8], w, h| {
            if avenue::platform::frame::commit_progress(bgra, w, h).is_some()
                && !FRAME_WAKE_PENDING.swap(true, Ordering::AcqRel)
            {
                let _ = proxy.send_event(FrameReady);
            }
        })));
    }
    // The rest of MacDisplay::SetupDisplay once the canvas set the driver's mode: Window's screen
    // and the event queue at the mode's size, and the window (the main thread).
    {
        let (gs, queue) = (gs.clone(), queue.clone());
        avenue::canvas_mode::set_screen_hook(Some(Rc::new(move |w, h, full| {
            avenue::canvas_mode::resize_gzwin_screen(&gs, &queue, w, h);
            let _ = mode_tx.send((w, h, full));
        })));
    }
    {
        let (gs, driver) = (gs.clone(), driver.clone());
        avenue::platform::set_compose_3d(Some(Rc::new(move |area| {
            avenue::platform::compose_driver_frame(&gs, &driver, area);
        })));
    }
    {
        let (gs, driver) = (gs.clone(), driver.clone());
        av_win::draw_support::set_compose_window_3d(Some(Rc::new(move |area| {
            avenue::platform::compose_driver_window(&gs, &driver, area);
        })));
    }

    let args = with_native_resolution(game_command_line(std::env::args()), native);
    if !fw.s_init(&args, false) {
        framework::av_danger!("engine", "sInit failed; unported: {:?}", avenue::not_ported::reported());
        return;
    }
    // This exists only in Avenue, and is off unless a test build sets it
    // (crates/av-test/src/bin/sc4game.rs).
    avenue::test_hooks::run_after_init(&avenue::test_hooks::AfterInit {
        fw: &fw,
        queue: &queue,
        sender: &hook_sender,
        size: gs.physical_size(),
    });
    // This exists only in Avenue: with the HTML HUD on, the game's own UI is kept off the screen from the
    // first frame (the splash).
    #[cfg(feature = "blitz-ui")]
    avenue::ui_bridge::gate_classic_ui();
    let win = app.get_win_app().expect("cWinSC4App");
    // This exists only in Avenue: with `AVENUE_FRAME_LOG` in a live run, the mods' hook sites are timed
    // for the `mods` field of the `frame-log game` line; unlogged and deterministic runs never time them.
    let frame_log = avenue::platform::frame::frame_log().map(|_| std::cell::RefCell::default());
    if frame_log.is_some() && !framework::clock::deterministic() {
        av_mods::site::set_timing(true);
    }
    let present: ServiceRef = Rc::new(PresentTick {
        gs,
        driver: driver.clone(),
        proxy,
        shot: std::env::var("AVENUE_SHOT").ok(),
        splash_shot: std::env::var("AVENUE_SHOT_SPLASH").ok(),
        win,
        frames: Cell::new(0),
        region_frames: Cell::new(0),
        enter_city: std::env::var("AVENUE_ENTER_CITY").ok().and_then(|s| s.parse().ok()),
        city_shot: std::env::var("AVENUE_SHOT_CITY").ok(),
        city_shot_frame: std::env::var("AVENUE_SHOT_CITY_FRAME").ok().and_then(|s| s.parse().ok()).unwrap_or(30),
        city_frames: Cell::new(0),
        city_input: city_input::CityInput::from_env(key_state),
        scale: Cell::new(scale),
        frame_log,
        last_mod_frame: Cell::new(None),
        hud_cpu: Cell::new(None),
        sender: hook_sender,
        qa: qa::start_from_env(),
    });
    fw.add_to_tick(present);
    // This exists only in Avenue (see IntroRun): the boot above ran while the intro movies play;
    // the Run loop (the first paint, the splash's timer, the frames) waits for their end. A closed
    // channel (the main thread gone) lets it go on.
    let _ = go_rx.recv();
    fw.run();
}

/// Marks the game thread done (on return or unwind) and wakes the winit loop's next turn.
struct DoneOnDrop(Arc<AtomicBool>);
/// Set when the game thread unwinds from a panic (the process then exits with 101).
static GAME_PANICKED: AtomicBool = AtomicBool::new(false);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        if std::thread::panicking() {
            GAME_PANICKED.store(true, Ordering::Release);
        }
        self.0.store(true, Ordering::Release);
    }
}

/// The game's data outside the .app: `AVENUE_GAMEDATA` (see
/// `Application::setup_directories_from_bundle`) when set, else the Steam
/// install's `GameData` (`framework::install_dir`: the default Steam location of this platform).
fn find_game_data() {
    if std::env::var_os("AVENUE_GAMEDATA").is_some() {
        return;
    }
    if let Some(gd) = framework::install_dir::default_game_data_dir() {
        // SAFETY: before any other thread exists.
        unsafe { std::env::set_var("AVENUE_GAMEDATA", gd) };
    }
}

/// `--real-user-dir`: the owner's real `~/Documents/SimCity 4` instead of the
/// sandbox copy (`avenue::platform::documents_folder`). Set before any thread.
fn real_user_dir_flag() {
    if std::env::args().skip(1).any(|a| a == REAL_USER_DIR_FLAG) {
        framework::av_warn!("engine", "--real-user-dir: using the real ~/Documents/SimCity 4");
        // SAFETY: before any other thread exists.
        unsafe { std::env::set_var(avenue::platform::REAL_USER_DIR_ENV, "1") };
    }
}

/// `pub` for the av_test build of this binary (crates/av-test/src/bin/sc4game.rs).
pub fn main() {
    // First, before any code that may draw `rand()`.
    win32_parity_flag();
    // `avenue ui preview` draws the HTML HUD for theme authors and exits: no window, GPU device or game data.
    #[cfg(feature = "blitz-ui")]
    if let Some(code) = avenue::ui_bridge::preview::main_from_args(&std::env::args().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    // `avenue --mod-run <id> [args]` runs one mod's command line with no window and exits with the mod's code.
    if let Some(code) = avenue::mod_cli::main_from_args(&std::env::args().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    // Before any plugin file is opened (see `avenue::os::raise_open_file_limit`).
    let _ = avenue::os::raise_open_file_limit();
    vanilla_flag();
    real_user_dir_flag();
    find_game_data();
    select_ui_theme();
    if std::env::var_os("AVENUE_BACKGROUND").is_some() {
        os::disable_app_nap();
    }
    let limit = std::env::var("AVENUE_SECONDS").ok().and_then(|s| s.parse::<u64>().ok()).map(Duration::from_secs);
    // The event loop first: the game thread wakes it (FrameReady) through its proxy.
    let el = EventLoop::<FrameReady>::with_user_event().build().expect("event loop");
    let proxy = el.create_proxy();
    let (sender_tx, sender_rx) = std::sync::mpsc::channel::<CanvasEventSender>();
    let (setup_tx, setup_rx) = std::sync::mpsc::channel();
    let (mode_tx, mode_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    let start_full =
        startup_full_screen(&game_command_line(std::env::args()), std::env::var_os("AVENUE_BACKGROUND").is_some());
    let game_done = Arc::new(AtomicBool::new(false));
    let done = DoneOnDrop(game_done.clone());
    let game_thread = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let done = done;
            game(proxy, &sender_tx, &setup_rx, mode_tx, &go_rx);
            // The framework's main returns 0 after the run loop, and the process ends there. The three shutdown phases never run (see av_base::framework), and no service, window or city is torn down. Returning from this thread would run its thread-local destructors (the services' faces, rz::FACES), a teardown in an order nobody defined (the Lua close looked up a registry that had already been dropped). The thread parks instead, and `main` exits the process.
            drop(done);
            loop {
                std::thread::park();
            }
        })
        .expect("game thread");
    let sender = sender_rx.recv().expect("event sender");
    let mut app = App {
        window: None,
        presentation: None,
        input: None,
        sender: Some(sender.clone()),
        setup_tx: Some(setup_tx),
        mode_rx,
        started: Instant::now(),
        limit,
        print_rect: std::env::var("AVENUE_RECT").is_ok(),
        present_log: avenue::platform::frame::frame_log().map(|_| present::PresentLog::default()),
        game_done,
        limit_sent: None,
        quit_sender: sender.clone(),
        cursor_generation: 0,
        cursor_cache: CursorCache::default(),
        mod_input: avenue::mod_world::MainThreadInput::new(),
        want_intro: avenue::intro_movie::intro_enabled(
            |k| std::env::var(k).ok(),
            &std::env::args().collect::<Vec<_>>(),
        ),
        intro: None,
        start_full,
        exclusive_full: resolve_exclusive_fullscreen(
            std::env::var("AVENUE_EXCLUSIVE_FULLSCREEN").ok().as_deref(),
            &std::env::args().collect::<Vec<_>>(),
        ),
        exclusive_display: None,
        go_tx: Some(go_tx),
        frame_pending: false,
        canvas: INITIAL,
        fps_hud: Some(FpsHud::new(
            fps_hud_mode(&std::env::args().collect::<Vec<_>>(), std::env::var(HudMode::ENV).ok().as_deref()),
            avenue::platform::fps_hud::allowed(),
        )),
        hud_allowed: avenue::platform::fps_hud::allowed(),
        modifiers: winit::keyboard::ModifiersState::empty(),
        ime_gate: ImeFocusGate::new(),
        hud_key_held: false,
    };
    if let Some(mode) = app.fps_hud.as_ref().map(FpsHud::mode)
        && mode != HudMode::Off
    {
        framework::av_info!("engine", "FPS HUD {} (Ctrl+Shift+F cycles)", mode.name());
    }
    el.run_app(&mut app).expect("run");
    app.release_display();
    // This exists only in Avenue: the present thread stops before the exit (it may be presenting into the window).
    if let Some(p) = app.presentation.as_mut() {
        p.stop();
    }
    // The game thread parks after Run (see above); one that ended unwound from a panic.
    if GAME_PANICKED.load(Ordering::Acquire) {
        let _ = game_thread.join();
        std::process::exit(101);
    }
    // This exists only in Avenue: join the render thread (AVENUE_RENDER_THREAD=1; no-op inline)
    // before the exit.
    graphic::wgpu_driver::shutdown();
    // The framework's main returns 0, so the process exits with status 0.
    std::process::exit(0);
}

/// The top left corner that centers a window of `win_w` x `win_h` in the usable rectangle
/// (the screen without the menu bar and the Dock), kept inside it: the left and top edges never go
/// before the rectangle's, and the bottom and right never past its end unless the window is larger,
/// in which case the top left stays at the rectangle's so the titlebar remains reachable.
fn center_window_in_usable_rect(ux: i32, uy: i32, uw: i32, uh: i32, win_w: i32, win_h: i32) -> (i32, i32) {
    let fit = |origin: i32, avail: i32, size: i32| (origin + (avail - size) / 2).min(origin + avail - size).max(origin);
    (fit(ux, uw, win_w), fit(uy, uh, win_h))
}

#[cfg(test)]
mod tests {
    /// Behaviour: a full-screen start on a notched panel takes the desktop from the window's inner size (below the
    /// notch, 4112 x 2580 at 2x: 2056 x 1290), not the whole panel's 2056 x 1329; a windowed start, an inner size not
    /// known yet (0), or one still in the full-screen transition (narrower or taller than the panel) takes the
    /// monitor's. Why: the panel's size put the game at 1329 rows the window cannot show, so the presenter scaled it
    /// by a fraction with black bars at the sides.
    #[test]
    fn a_full_screen_desktop_is_the_area_below_the_notch() {
        let monitor = (4112, 2658);
        assert_eq!(fullscreen_logical_desktop(true, (4112, 2580), monitor, 2.0), (2056, 1290));
        assert_eq!(fullscreen_logical_desktop(false, (4112, 2580), monitor, 2.0), (2056, 1329));
        assert_eq!(fullscreen_logical_desktop(true, (0, 0), monitor, 2.0), (2056, 1329));
        assert_eq!(fullscreen_logical_desktop(true, (4112, 0), monitor, 2.0), (2056, 1329));
        assert_eq!(fullscreen_logical_desktop(true, (0, 2580), monitor, 2.0), (2056, 1329));
        assert_eq!(fullscreen_logical_desktop(true, (2560, 1600), monitor, 2.0), (2056, 1329), "in transition");
        assert_eq!(fullscreen_logical_desktop(true, (4112, 2700), monitor, 2.0), (2056, 1329), "taller than the panel");
        assert_eq!(fullscreen_logical_desktop(true, (1920, 1080), (1920, 1080), 1.0), (1920, 1080));
        assert_eq!(fullscreen_logical_desktop(true, (3024, 1890), (3024, 1964), 1.5), (2016, 1260));
    }

    /// Behaviour: `--vanilla` never reaches the game's command line, and the other switches stay.
    /// Why: front-end only; the original's parser must not see it on any OS.
    #[test]
    fn vanilla_flag_is_stripped_from_the_game_command_line() {
        let args = |v: &[&str]| game_command_line(v.iter().map(|s| (*s).to_owned()));
        assert_eq!(args(&["avenue", "--vanilla", "-f", "-r1280x800x32"]), ["avenue", "-f", "-r1280x800x32"]);
        assert_eq!(args(&["avenue", "--real-user-dir", "--vanilla"]), ["avenue", "-w"]);
    }

    /// Behaviour: `--win32-parity` (alone or `=<boolean>`) never reaches the game's command line, wherever it stands,
    /// and the game's own switches stay in order; a near spelling or another value is left for the game.
    /// Why: it is the front end's switch (`framework::platform_mode`), read before the game starts; the game's
    /// command-line reader must see the same line as without it.
    #[test]
    fn win32_parity_flag_is_stripped_from_the_game_command_line() {
        let args = |v: &[&str]| game_command_line(v.iter().map(|s| (*s).to_owned()));
        assert_eq!(args(&["avenue", "--win32-parity", "-f", "-r1280x800x32"]), ["avenue", "-f", "-r1280x800x32"]);
        assert_eq!(args(&["avenue", "-w", "--win32-parity"]), ["avenue", "-w"]);
        assert_eq!(args(&["avenue", "--win32-parity", "--vanilla", "--real-user-dir"]), ["avenue", "-w"]);
        assert_eq!(args(&["avenue", "-win32-parity"]), ["avenue", "-win32-parity", "-w"]);
        assert_eq!(args(&["avenue", "--win32-parity=1", "-f"]), ["avenue", "-f"]);
        assert_eq!(args(&["avenue", "-f", "--win32-parity=false"]), ["avenue", "-f"]);
        assert_eq!(args(&["avenue", "--win32-parity=maybe", "-f"]), ["avenue", "--win32-parity=maybe", "-f"]);
    }

    /// Behaviour: vanilla mode has no native startup resolution and no display-period decoupling (the original's
    /// 30/20/15 fps cap), while the same inputs outside vanilla keep them where they were.
    /// Why: port-only live-play enhancements; `--vanilla` is the original.
    #[test]
    fn vanilla_turns_off_native_resolution_and_decoupling() {
        {
            let _g = framework::vanilla::force_vanilla(true);
            assert_eq!(live_native_resolution((2560, 1440)), None);
            assert!(!frame_decoupling_allowed(false, false, false, false));
            assert!(!frame_decoupling_allowed(false, true, false, false));
        }
        let _g = framework::vanilla::force_vanilla(false);
        assert!(frame_decoupling_allowed(false, false, false, false));
        assert!(!frame_decoupling_allowed(true, false, false, false));
        assert!(frame_decoupling_allowed(true, true, false, false));
        assert!(!frame_decoupling_allowed(false, false, true, false));
    }

    /// Behaviour: a deterministic run never decouples the frame pacing from the simulator's 30/20/15 fps cap, even
    /// when everything else would allow it (live play, `AVENUE_FPS_DECOUPLE=1`, no original cap), while the same
    /// inputs outside deterministic mode still decouple.
    /// Why: decoupled frame pacing is a live-only performance change; a deterministic run must keep the original's
    /// cadence, which the scenarios and saves are checked against.
    #[test]
    fn deterministic_runs_never_decouple_the_frame_pacing() {
        let _g = framework::vanilla::force_vanilla(false);
        assert!(!frame_decoupling_allowed(false, false, false, true));
        assert!(!frame_decoupling_allowed(true, true, false, true));
        assert!(frame_decoupling_allowed(false, false, false, false));
        assert!(frame_decoupling_allowed(true, true, false, false));
    }

    /// Behaviour: in vanilla mode the HTML HUD theme is never selected, whatever the command line names.
    /// Why: port-only; `--vanilla` keeps the classic UI.
    #[test]
    fn vanilla_selects_no_ui_theme() {
        let _g = framework::vanilla::force_vanilla(true);
        select_ui_theme();
        #[cfg(feature = "blitz-ui")]
        assert!(!avenue::ui_bridge::enabled());
    }

    use super::{
        CanvasEvent, HudKey, HudMode, INITIAL, WindowEvent, WinitInput, center_window_in_usable_rect,
        choose_exclusive_video_mode, fps_hud_mode, frame_decoupling_allowed, frame_period_ms, fullscreen_change,
        fullscreen_logical_desktop, game_command_line, hud_key, is_hud_hotkey, live_native_resolution, present,
        resolve_exclusive_fullscreen, route_cursor_moved, select_ui_theme, split_ui_theme, startup_full_screen,
        with_native_resolution,
    };
    use framework::cast::*;

    /// A 120 Hz display is not capped below its rate, `AVENUE_MAX_FPS=n` caps at n, and `0` /
    /// `uncapped` leave only the 1 ms floor.
    #[test]
    fn frame_period_follows_the_display_unless_capped() {
        assert_eq!(frame_period_ms(None, None, Some(120_000)), 8);
        assert_eq!(frame_period_ms(None, None, Some(60_000)), 16);
        assert_eq!(frame_period_ms(None, None, None), 16);
        assert_eq!(frame_period_ms(Some("30"), None, Some(120_000)), 33);
        assert_eq!(frame_period_ms(Some("0"), None, Some(60_000)), 1);
        assert_eq!(frame_period_ms(Some("uncapped"), None, Some(120_000)), 1);
        assert_eq!(frame_period_ms(Some("off"), None, Some(120_000)), 1);
        assert_eq!(frame_period_ms(Some("Unlimited"), None, Some(120_000)), 1);
        assert_eq!(frame_period_ms(Some("nonsense"), None, Some(120_000)), 8);
    }

    /// Behaviour: with VSync switched off (`AVENUE_VSYNC=0`) and no frame cap (`AVENUE_MAX_FPS` unset, empty or not
    /// a number, or one of the uncapped words), the loop gets the shortest period (1 ms), not the display's refresh;
    /// a numeric cap still decides, and VSync on or unset keeps the display's refresh.
    /// Why: the simulation slice fills each frame up to the period, so an 8 ms period (120 Hz display) held a game
    /// launched with VSync off and no limit at about 125 fps, whatever the presenter allowed.
    #[test]
    fn vsync_off_without_a_cap_leaves_the_loop_uncapped() {
        for hz in [Some(120_000), Some(60_000), None] {
            assert_eq!(frame_period_ms(None, Some("0"), hz), 1, "{hz:?}");
            assert_eq!(frame_period_ms(None, Some(" 0 "), hz), 1, "{hz:?}");
            assert_eq!(frame_period_ms(Some(""), Some("0"), hz), 1, "{hz:?}");
            assert_eq!(frame_period_ms(Some("nonsense"), Some("0"), hz), 1, "{hz:?}");
            for word in ["0", "off", "uncapped", "Unlimited"] {
                assert_eq!(frame_period_ms(Some(word), Some("0"), hz), 1, "{word} {hz:?}");
            }
        }
        assert_eq!(frame_period_ms(Some("60"), Some("0"), Some(120_000)), 16, "a cap still decides");
        assert_eq!(frame_period_ms(Some("240"), Some("0"), Some(120_000)), 4);
        assert_eq!(frame_period_ms(None, Some("1"), Some(120_000)), 8, "VSync on: the display's rate");
        assert_eq!(frame_period_ms(None, Some(""), Some(120_000)), 8, "no switch: the display's rate");
    }

    /// Centering keeps the window inside the usable area: a 2056x1329 display with a 38 point menu bar and an
    /// 80 point Dock at the bottom must not push the window's bottom behind the Dock or its top under the bar.
    #[test]
    fn window_centers_inside_the_usable_area_below_the_menu_bar_and_above_the_dock() {
        let (ux, uy, uw, uh) = (0, 38, 2056, 1329 - 38 - 80);
        for (ww, wh) in [(1024, 768), (1600, 1100), (2056, 1211)] {
            let (x, y) = center_window_in_usable_rect(ux, uy, uw, uh, ww, wh);
            assert!(y >= uy && y + wh <= uy + uh, "{ww}x{wh} at y={y}");
            assert!(x >= ux && x + ww <= ux + uw);
        }
        assert_eq!(center_window_in_usable_rect(ux, uy, uw, uh, 1024, 768), (516, 38 + (1211 - 768) / 2));
    }

    /// A Dock on the left or right moves the usable area sideways; the window never starts before it.
    #[test]
    fn window_centers_inside_a_usable_area_with_a_side_dock() {
        let (x, _) = center_window_in_usable_rect(80, 38, 1976, 1211, 1024, 768);
        assert_eq!(x, 80 + (1976 - 1024) / 2);
        let (x, _) = center_window_in_usable_rect(80, 38, 1976, 1211, 1976, 768);
        assert_eq!(x, 80);
        let (x, _) = center_window_in_usable_rect(80, 38, 1976, 1211, 2400, 768);
        assert_eq!(x, 80);
    }

    /// A window taller than the usable area starts at its top so the titlebar stays reachable.
    #[test]
    fn window_taller_than_the_usable_area_keeps_its_titlebar_reachable() {
        assert_eq!(center_window_in_usable_rect(0, 38, 2056, 1211, 1024, 1500).1, 38);
    }

    /// `--ui-theme` is the front end's switch: both spellings name the theme, the last one wins, and the game's
    /// command-line reader gets the line without it (it would take the theme's name for a file to open).
    #[test]
    fn ui_theme_switch_is_taken_off_the_game_command_line() {
        let line = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(split_ui_theme(&line(&["avenue", "-w"])), (line(&["avenue", "-w"]), None));
        assert_eq!(
            split_ui_theme(&line(&["avenue", "--ui-theme", "modern-l", "-w"])),
            (line(&["avenue", "-w"]), Some("modern-l".into()))
        );
        assert_eq!(
            split_ui_theme(&line(&["avenue", "--ui-theme=a", "--ui-theme", "b"])),
            (line(&["avenue"]), Some("b".into()))
        );
        assert_eq!(game_command_line(line(&["avenue", "--ui-theme", "modern-l"])), ["avenue", "-w"]);
        // `default` is the built-in default theme's name, `console` its older one: both pass through as named.
        for name in ["default", "console"] {
            assert_eq!(split_ui_theme(&line(&["avenue", "--ui-theme", name])), (line(&["avenue"]), Some(name.into())));
        }
    }

    /// `--ui-theme default` opens the HTML HUD on the theme built into the game, loaded clean.
    #[cfg(feature = "blitz-ui")]
    #[test]
    fn the_default_ui_theme_is_the_built_in_one() {
        let line = ["avenue", "--ui-theme", "default"].map(String::from);
        let (_, theme) = split_ui_theme(&line);
        let theme = avenue::ui_bridge::theme_of(theme.as_deref()).expect("a named theme opts the HUD in");
        assert_eq!(theme, avenue::ui_bridge::DEFAULT_THEME);
        let themes = avenue_ui::ThemeSet::builtin(&theme);
        assert_eq!(themes.errors, Vec::new());
        assert_eq!(themes.id(), avenue::ui_bridge::DEFAULT_THEME);
    }
    use avenue::canvas_mode::{ensure_display_mode, native_startup_resolution};

    /// Live play: with no `-r`, the display's logical size is appended with `-CustomResolution:enabled`, so the startup-resolution check keeps a non-4:3 size.
    #[test]
    fn native_resolution_is_added_without_r() {
        let a = with_native_resolution(args(&["avenue"]), Some((1512, 982)));
        assert_eq!(a, ["avenue", "-w", "-CustomResolution:enabled", "-r1512x982x32"]);
        assert_eq!(with_native_resolution(args(&["avenue"]), None), ["avenue", "-w"]);
    }

    /// An explicit `-r` (any case: `IsCharSwitchPresent` takes `-r`/`-R`) or `CustomResolution`
    /// switch is the user's: nothing is added.
    #[test]
    fn explicit_resolution_switches_win() {
        for s in ["-r1280x800x32", "-R1600x1200x32", "-CustomResolution:off", "/customresolution:on"] {
            let a = args(&["avenue", s]);
            assert_eq!(with_native_resolution(a.clone(), Some((1920, 1080))), a, "{s}");
        }
    }

    /// A switch that merely starts with `r` (`-radio:off`) is no resolution: the native size is
    /// still added, ahead of it, because the reader takes the first `-r` argument.
    #[test]
    fn radio_switch_is_not_a_resolution() {
        let a = with_native_resolution(args(&["avenue", "-radio:off"]), Some((1920, 1080)));
        assert_eq!(a, ["avenue", "-CustomResolution:enabled", "-r1920x1080x32", "-radio:off", "-w"]);
        for s in ["-r1920x1080x32", "-r\"1920x1080x32\""] {
            let a = args(&["avenue", s]);
            assert_eq!(with_native_resolution(a.clone(), Some((1512, 982))), a, "{s}");
        }
    }

    /// The bounds of a native size taken as the resolution, and the listed full screen mode.
    #[test]
    fn native_bounds_and_listed_mode() {
        assert_eq!(native_startup_resolution((1728, 1117)), Some((1728, 1117)));
        assert_eq!(native_startup_resolution((3440, 1440)), Some((3440, 1440)));
        assert_eq!(native_startup_resolution((800, 600)), None);
        assert_eq!(native_startup_resolution((5120, 2880)), None);
        let mut m = vec![(1920, 1080, 32)];
        ensure_display_mode(&mut m, 1920, 1080);
        ensure_display_mode(&mut m, 1512, 982);
        assert_eq!(m, [(1920, 1080, 32), (1512, 982, 32)]);
    }

    fn args(v: &[&str]) -> Vec<String> {
        game_command_line(v.iter().map(|s| (*s).to_string()))
    }

    /// No switch: the front end adds `-w`, since the preferences default to full screen. The run starts windowed, and the window is not made full screen before the boot.
    #[test]
    fn no_switch_starts_windowed() {
        let a = args(&["avenue"]);
        assert_eq!(a, ["avenue", "-w"]);
        assert!(!startup_full_screen(&a, false));
    }

    /// The switch lookup accepts `f` in any case with the prefixes `/`, `-`, `\\`: every spelling
    /// starts full screen, and the front end adds no `-w` over it.
    #[test]
    fn f_switch_starts_full_screen() {
        for s in ["-f", "/f", "-F", "/F", "\\f", "\\F"] {
            let a = args(&["avenue", s]);
            assert_eq!(a, ["avenue", s], "{s}");
            assert!(startup_full_screen(&a, false), "{s}");
        }
    }

    /// Every spelling of the `w` switch counts as the user's own: no second `-w` is added.
    #[test]
    fn w_switch_spellings_are_not_repeated() {
        for s in ["-w", "/w", "-W", "\\w"] {
            assert_eq!(args(&["avenue", s]), ["avenue", s], "{s}");
        }
    }

    /// `ReadCommandLine` reads "-f" then "-w": "-w" clears the flag whatever the order.
    #[test]
    fn w_switch_wins_over_f() {
        assert!(!startup_full_screen(&args(&["avenue", "-f", "-w"]), false));
        assert!(!startup_full_screen(&args(&["avenue", "-w", "-f"]), false));
        assert!(!startup_full_screen(&args(&["avenue", "-w"]), false));
    }

    /// A background run (`AVENUE_BACKGROUND`) is a minimized window whatever the mode, as
    /// `apply_mode` keeps it: never full screen at the start either.
    #[test]
    fn background_run_never_starts_full_screen() {
        assert!(!startup_full_screen(&args(&["avenue", "-f"]), true));
    }

    /// `--real-user-dir` is the front end's and never reaches `sInit`; other switches stay.
    #[test]
    fn real_user_dir_is_dropped_and_switches_kept() {
        assert_eq!(args(&["avenue", "--real-user-dir", "-f", "-r1280x800x32"]), ["avenue", "-f", "-r1280x800x32"]);
        assert_eq!(args(&[]), ["SimCity 4", "-w"]);
    }

    /// The game pixels `WinitInput` sends for cursor positions routed through `map` (the window's own path).
    fn routed(map: present::SurfaceMap, scale: f64, points: &[(f64, f64)]) -> Vec<(i32, i32)> {
        let (queue, sender) = av_win::platform::WinEventQueue::new();
        let mut input = WinitInput::new(sender, INITIAL, scale);
        input.handle(&WindowEvent::Resized(winit::dpi::PhysicalSize::new(map.surface.0, map.surface.1)));
        // As `App::apply_mode` sets the input up in full screen: the surface's points, never the monitor's.
        input.set_canvas_size(map.canvas.0, map.canvas.1, map.surface_points(scale));
        let mut out = Vec::new();
        for &(x, y) in points {
            route_cursor_moved(&mut input, map, x, y);
            queue.pump_os();
            while let Some(ev) = queue.pop() {
                if let CanvasEvent::Mouse { x, y, .. } = ev {
                    out.push((x, y));
                }
            }
        }
        out
    }

    /// A screen whose every pixel names itself (x in red and green's low half, y in blue and green's high half),
    /// in the compositor's UI layer format (B, G, R, A, opaque).
    fn self_naming_screen(w: u32, h: u32) -> Vec<u8> {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (r, b) = ((x & 0xff) as u8, (y & 0xff) as u8);
                let g = u8::try_from(((x >> 8) & 0xf) | (((y >> 8) & 0xf) << 4)).unwrap();
                px.extend_from_slice(&[b, g, r, 255]);
            }
        }
        px
    }

    /// The game pixel a composed RGBA pixel shows (the inverse of [`self_naming_screen`]).
    fn named(rgba: &[u8], i: usize) -> (i32, i32) {
        let (r, g, b) = (u32::from(rgba[i]), u32::from(rgba[i + 1]), u32::from(rgba[i + 2]));
        ((r | ((g & 0xf) << 8)).cast_signed(), (b | ((g >> 4) << 8)).cast_signed())
    }

    /// Behaviour: at 1:1 and integer scales (windowed, a Retina window, a game screen larger than the surface)
    /// the cursor anywhere in a surface pixel hits exactly the game pixel the compositor drew there, checked
    /// pixel by pixel against the compositor's own CPU composite. Why: what is hit must be what is shown.
    #[test]
    fn the_cursor_hits_the_pixel_the_compositor_draws_at_integer_scales() {
        for (canvas, surface, scale) in [
            ((1024, 768), (1024, 768), 1.0),
            ((1512, 982), (3024, 1964), 2.0),
            ((800, 600), (2400, 1800), 3.0),
            ((2048, 1536), (1024, 768), 1.0),
        ] {
            let map = present::SurfaceMap { surface, canvas };
            let screen = self_naming_screen(canvas.0, canvas.1);
            let shown = graphic::wgpu_driver::compositor::composite_cpu(
                &screen, canvas.0, canvas.1, None, surface.0, surface.1,
            );
            for y in 0..surface.1 {
                for x in 0..surface.0 {
                    let want = named(&shown, ((y * surface.0 + x) * 4) as usize);
                    for (dx, dy) in [(0.0, 0.0), (0.5, 0.5), (0.99, 0.99)] {
                        let got = map.to_canvas(f64::from(x) + dx, f64::from(y) + dy);
                        assert_eq!(got, want, "{canvas:?} on {surface:?} at ({x}+{dx}, {y}+{dy})");
                    }
                }
            }
            // And through the input: the surface's far corner hits what the compositor drew there (the screen's own
            // far corner, except on a screen larger than the surface, where the corner pixel shows its block's first).
            let (sw, sh) = (f64::from(surface.0), f64::from(surface.1));
            let far = named(&shown, ((surface.0 * surface.1 - 1) * 4) as usize);
            assert_eq!(routed(map, scale, &[(0.5, 0.5), (sw - 0.5, sh - 0.5)]), [(0, 0), far], "{canvas:?}");
        }
    }

    /// Behaviour: where the surface is no multiple of the screen (macOS full screen below a camera housing, a
    /// 4:3 screen stretched over a 16:10 display, a fractional scale factor) the compositor blends, and the cursor
    /// hits the game pixel holding the surface pixel's centre, the one the blend weighs most. Every game row and
    /// column is reachable, in order, and the far edge is the screen's last pixel.
    #[test]
    fn the_cursor_hits_the_blend_s_main_pixel_at_other_scales() {
        for (canvas, surface) in [
            ((1512, 982), (3024, 1900)),
            ((1024, 768), (2560, 1600)),
            ((1280, 800), (1920, 1200)),
            ((1366, 768), (1920, 1080)),
        ] {
            let map = present::SurfaceMap { surface, canvas };
            for (n, s, pick) in [
                (canvas.0, surface.0, (|m: present::SurfaceMap, p: f64| m.to_canvas(p, 0.0).0) as fn(_, _) -> i32),
                (canvas.1, surface.1, |m: present::SurfaceMap, p: f64| m.to_canvas(0.0, p).1),
            ] {
                let mut seen = vec![false; n as usize];
                let mut last = -1;
                for p in 0..s {
                    let centre = f64::from(p) + 0.5;
                    let want = (centre * f64::from(n) / f64::from(s)).floor().trunc_sat::<i32>();
                    let got = pick(map, f64::from(p) + 0.25);
                    assert_eq!(got, want, "{canvas:?} on {surface:?}, surface pixel {p}");
                    assert!(got >= last, "{canvas:?} on {surface:?}: the map goes back at {p}");
                    last = got;
                    seen[got.cast_unsigned() as usize] = true;
                }
                assert!(seen.iter().all(|&s| s), "{canvas:?} on {surface:?}: a game pixel nobody can hit");
                assert_eq!(last, n.cast_signed() - 1);
            }
        }
    }

    /// Owner report: in full screen on a Mac laptop with a camera notch the UI's hit areas sat below the buttons drawn. The
    /// window's content is 3024x1900 pixels (below the camera housing), the monitor 3024x1964; the screen is
    /// 1512x982. The old full screen set-up took the monitor's size for the window, so the bottom surface row hit
    /// game row 949 while it shows row 981 (up to 32 points apart). The cursor now goes through the presenter's
    /// own map.
    #[test]
    fn notched_full_screen_hits_the_row_drawn_under_the_cursor() {
        let map = present::SurfaceMap { surface: (3024, 1900), canvas: (1512, 982) };
        let hits = routed(map, 2.0, &[(1000.0, 1899.5), (1000.0, 0.2), (1000.0, 950.0), (3023.9, 1000.0)]);
        assert_eq!(hits, [(500, 981), (500, 0), (500, 491), (1511, 517)]);
        // The bottom bar the UI draws on rows 950..982 is hit on exactly the surface rows that show it.
        let first_row = (0..1900u32).find(|&y| map.to_canvas(0.0, f64::from(y) + 0.5).1 >= 950).unwrap();
        assert_eq!(first_row, (950.0f64 * 1900.0 / 982.0).ceil().trunc_sat::<u32>() - 1);
        // The old way, for the record: the window taken as the monitor's 1512x982 points.
        let (queue, sender) = av_win::platform::WinEventQueue::new();
        let mut input = WinitInput::new(sender, INITIAL, 2.0);
        input.set_canvas_size(1512, 982, (1512.0, 982.0));
        input.handle(&WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(1000.0, 1899.5),
        });
        queue.pump_os();
        let mut old = None;
        while let Some(ev) = queue.pop() {
            if let CanvasEvent::Mouse { x, y, .. } = ev {
                old = Some((x, y));
            }
        }
        assert_eq!(old, Some((500, 949)), "the old map is 32 rows off at the bottom");
    }

    /// Behaviour: a windowed Retina window (the common case) maps a physical position to half of it, and a drag
    /// that left the window keeps going on the same line until the input's clamp keeps it on the screen.
    #[test]
    fn windowed_retina_and_positions_off_the_window() {
        let map = present::SurfaceMap { surface: (2048, 1536), canvas: (1024, 768) };
        assert_eq!(map.to_canvas(1000.0, 500.0), (500, 250));
        assert_eq!(map.to_canvas(-3.0, -0.5), (-2, -1));
        assert_eq!(map.to_canvas(5000.0, 1600.0), (2500, 800));
        assert_eq!(map.surface_points(2.0), (1024.0, 768.0));
        assert_eq!(routed(map, 2.0, &[(-40.0, -40.0), (9000.0, 9000.0)]), [(0, 0), (1023, 767)]);
        // A surface not yet sized maps nothing out of range.
        let empty = present::SurfaceMap { surface: (0, 0), canvas: (1024, 768) };
        assert_eq!(empty.to_canvas(0.5, 0.5), (0, 0));
        assert_eq!(empty.to_canvas(f64::NAN, f64::INFINITY).0, 0);
    }

    /// Behaviour: the readout's hotkey is Ctrl+Shift+F only (every F key and Ctrl+F are the game's); its press
    /// cycles the mode once, and its repeats and release never reach the game, even when the modifiers went up
    /// first. In an automated run the keys are the game's.
    #[test]
    fn the_hud_hotkey_takes_only_ctrl_shift_f() {
        use winit::keyboard::{KeyCode, ModifiersState as M, PhysicalKey};
        let f = PhysicalKey::Code(KeyCode::KeyF);
        let cs = M::CONTROL | M::SHIFT;
        assert!(is_hud_hotkey(f, cs));
        for mods in [M::empty(), M::CONTROL, M::SHIFT, cs | M::ALT, cs | M::SUPER, M::SUPER | M::SHIFT] {
            assert!(!is_hud_hotkey(f, mods), "{mods:?}");
        }
        assert!(!is_hud_hotkey(PhysicalKey::Code(KeyCode::F11), cs));
        let mut held = false;
        assert_eq!(hud_key(&mut held, f, true, cs, true), HudKey::Cycle);
        assert_eq!(hud_key(&mut held, f, true, cs, true), HudKey::Taken, "a repeat");
        assert_eq!(hud_key(&mut held, f, false, M::empty(), true), HudKey::Taken, "the release after the modifiers");
        assert_eq!(hud_key(&mut held, f, true, M::empty(), true), HudKey::Game);
        assert_eq!(hud_key(&mut held, f, false, M::empty(), true), HudKey::Game);
        assert_eq!(hud_key(&mut held, PhysicalKey::Code(KeyCode::KeyG), true, cs, true), HudKey::Game);
        assert_eq!(hud_key(&mut held, f, true, cs, false), HudKey::Game, "not in an automated run");
        assert!(!held);
    }

    /// Behaviour: `--fps-hud` is the front end's: both spellings set the readout's mode over `AVENUE_FPS_HUD`, and
    /// the game's command-line reader never sees them.
    #[test]
    fn the_fps_hud_switch_is_the_front_end_s() {
        let line = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(fps_hud_mode(&line(&["avenue", "--fps-hud", "Full"]), Some("fps")), HudMode::Advanced);
        assert_eq!(fps_hud_mode(&line(&["avenue", "--fps-hud=time"]), None), HudMode::FpsTime);
        assert_eq!(fps_hud_mode(&line(&["avenue"]), Some("fps")), HudMode::Fps);
        assert_eq!(fps_hud_mode(&line(&["avenue"]), Some("nonsense")), HudMode::Off);
        assert_eq!(fps_hud_mode(&line(&["avenue"]), None), HudMode::Off);
        assert_eq!(
            game_command_line(line(&["avenue", "--fps-hud", "fps", "-f", "--fps-hud=advanced"])),
            ["avenue", "-f"]
        );
        assert_eq!(game_command_line(line(&["avenue", "--fps-hudx"])), ["avenue", "--fps-hudx", "-w"]);
    }

    /// The canvas's mode on a window that started full screen asks for no switch (no second
    /// macOS Space transition after the intro); a real change still switches both ways.
    #[test]
    fn fullscreen_is_switched_only_on_a_change() {
        assert_eq!(fullscreen_change(true, true), None);
        assert_eq!(fullscreen_change(false, false), None);
        assert_eq!(fullscreen_change(false, true), Some(true));
        assert_eq!(fullscreen_change(true, false), Some(false));
    }

    /// Behaviour: the exclusive mode is the monitor's native pixel size at its highest refresh rate; without the
    /// native size listed, the largest pixel count wins, again at its highest rate.
    /// Why: Direct-to-Display needs the panel's own mode (3456x2234 @ 120 Hz on a 16" MacBook Pro).
    #[test]
    fn exclusive_mode_picks_native_resolution_and_highest_refresh() {
        let modes = [
            ("native60", (3456, 2234), 60_000),
            ("native120", (3456, 2234), 120_000),
            ("small120", (1728, 1117), 120_000),
            ("wide144", (3840, 1600), 144_000),
            ("native48", (3456, 2234), 48_000),
        ];
        assert_eq!(choose_exclusive_video_mode(modes, (3456, 2234)), Some("native120"));
        // The monitor's size not listed: the largest pixel count (3456x2234 > 3840x1600), highest rate.
        assert_eq!(choose_exclusive_video_mode(modes, (5120, 2880)), Some("native120"));
        let others = [("a", (1920, 1080), 60_000), ("b", (2560, 1440), 60_000), ("c", (2560, 1440), 165_000)];
        assert_eq!(choose_exclusive_video_mode(others, (3000, 2000)), Some("c"));
    }

    /// Behaviour: the display capture with simple full screen (the whole panel, notch band included) is taken only
    /// for an exclusive full screen of a live, visible run on a platform that has it.
    /// Why: winit's exclusive full screen on macOS is a Spaces full screen below the camera housing, which
    /// WindowServer composites; automated and deterministic runs must never capture the display.
    #[test]
    fn simple_exclusive_display_only_in_live_visible_exclusive_full_screen() {
        assert!(super::simple_exclusive_wanted(true, true, true, false, false));
        assert!(!super::simple_exclusive_wanted(false, true, true, false, false), "not exclusive");
        assert!(!super::simple_exclusive_wanted(true, false, true, false, false), "not opted in");
        assert!(!super::simple_exclusive_wanted(true, true, false, false, false), "unsupported platform");
        assert!(!super::simple_exclusive_wanted(true, true, true, true, false), "deterministic");
        assert!(!super::simple_exclusive_wanted(true, true, true, false, true), "background");
    }

    /// Behaviour: no video modes give no exclusive mode (the caller falls back to borderless).
    #[test]
    fn exclusive_mode_falls_back_when_no_modes() {
        assert_eq!(choose_exclusive_video_mode::<&str>([], (3456, 2234)), None);
    }

    /// Behaviour: `AVENUE_EXCLUSIVE_FULLSCREEN` on (not empty, `0`, `false`, `off`) or `--exclusive-fullscreen`
    /// opts in; the switch never reaches the game's command line.
    #[test]
    fn resolve_exclusive_fullscreen_env_flag() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let plain = args(&["avenue", "-f"]);
        assert!(!resolve_exclusive_fullscreen(None, &plain));
        for off in ["", "0", "false", "OFF", " 0 "] {
            assert!(!resolve_exclusive_fullscreen(Some(off), &plain), "{off:?}");
        }
        for on in ["1", "true", "yes"] {
            assert!(resolve_exclusive_fullscreen(Some(on), &plain), "{on:?}");
        }
        let flagged = args(&["avenue", "--exclusive-fullscreen", "-f"]);
        assert!(resolve_exclusive_fullscreen(None, &flagged));
        assert!(resolve_exclusive_fullscreen(Some("0"), &flagged));
        // The program name alone is not the switch.
        assert!(!resolve_exclusive_fullscreen(None, &args(&["--exclusive-fullscreen"])));
        assert_eq!(game_command_line(flagged), ["avenue", "-f"]);
    }
}
