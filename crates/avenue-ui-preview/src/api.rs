//! The contract between the HTTP server and the engine: the commands the server sends, the replies it gets, and the
//! JSON bodies both sides read and write.
//!
//! The engine lives on one render thread (the Blitz document is never sent across threads); HTTP threads talk to it
//! through [`Command`]s over a channel and get a [`Reply`] back. The server's render loop drives the engine through
//! [`EngineApi`], so the server's own tests can run against a stand-in engine.
//!
//! No command takes a filesystem path: the theme or mod folder and the output folder are fixed on the command line.

use std::path::PathBuf;
use std::sync::Arc;

use avenue_ui::{UiError, UiStateSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::mods::ModCatalog;

/// The widest and tallest frame drawn, in physical pixels (logical side times scale): the backdrop is allocated
/// whole, so a larger side would ask for gigabytes.
pub const MAX_SIDE: u32 = 8192;

/// The largest scale (physical pixels per logical pixel).
pub const MAX_SCALE: u32 = 4;

/// The most input events one `POST /api/input` may carry (a drag sends a few at once).
pub const MAX_INPUT_EVENTS: usize = 64;

/// The most characters one `POST /api/type` may carry.
pub const MAX_TYPED_CHARS: usize = 256;

/// The longest step one [`ApiAction::Tick`] may advance time by, in seconds.
pub const MAX_TICK_SECONDS: f32 = 60.0;

/// How many logged calls [`StateView::log`] keeps.
pub const STATE_LOG_LEN: usize = 50;

/// The scene shown when none is asked for.
pub const DEFAULT_SCENE: &str = "mayor";

/// The six languages the preview offers, the same set the mods and the launcher ship.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "pt-BR")]
    PtBr,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "de")]
    De,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "zh-CN")]
    ZhCn,
}

impl Locale {
    /// Every language, English first.
    pub const ALL: [Locale; 6] = [Locale::En, Locale::PtBr, Locale::Es, Locale::De, Locale::Ru, Locale::ZhCn];

    /// The language tag: `en`, `pt-BR`, `es`, `de`, `ru` or `zh-CN`.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::PtBr => "pt-BR",
            Locale::Es => "es",
            Locale::De => "de",
            Locale::Ru => "ru",
            Locale::ZhCn => "zh-CN",
        }
    }

    /// The language a tag names, exactly as [`Locale::tag`] spells it.
    #[must_use]
    pub fn parse(tag: &str) -> Option<Locale> {
        Locale::ALL.into_iter().find(|locale| locale.tag() == tag)
    }
}

/// Where the theme comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeSource {
    /// A theme built into the game, by id (`default`, `console`, `modern-l`, `core`).
    Builtin(String),
    /// A theme folder (`theme.toml`, templates, CSS/SCSS), read with `ThemeSet::load_dir`.
    Dir(PathBuf),
    /// A mod folder (`mod.toml`): its theme is found the way the game finds it (`mods::resolve_mod_theme`).
    Mod(PathBuf),
}

/// What the theme watcher saw on one poll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchPoll {
    /// Nothing changed, or a change has not settled yet.
    Quiet,
    /// A change has settled: the theme should be read again.
    Changed,
    /// The watcher gave up (too many files, too deep); the message says why. The server keeps serving.
    Failed(String),
}

/// Something that tells the engine when the theme's files changed (the folder watcher, or a stand-in in tests).
pub trait ChangeSource: Send {
    /// Looks at the files once. Called every few hundred milliseconds from the render loop.
    fn poll(&mut self) -> WatchPoll;
}

/// How the engine starts.
pub struct EngineConfig {
    pub theme: ThemeSource,
    /// The frame's size in logical pixels; the frame itself is `width * scale` by `height * scale`.
    pub width: u32,
    pub height: u32,
    /// 1..=[`MAX_SCALE`].
    pub scale: u32,
    /// The scene shown first (a name or an alias from `scenes`).
    pub scene: String,
    pub locale: Locale,
    pub night: bool,
    /// The city runs by itself (date, funds, population, demand move) while the speed is above 0.
    pub simulate: bool,
    /// The mods listed in the options window's Mods tab; `None` gives the built-in sample mods.
    pub mods: Option<Box<dyn ModCatalog + Send>>,
    /// What tells the engine the theme changed; `None` for no hot reload.
    pub watcher: Option<Box<dyn ChangeSource>>,
}

impl Default for EngineConfig {
    fn default() -> EngineConfig {
        EngineConfig {
            theme: ThemeSource::Builtin(avenue_ui::DEFAULT_THEME.into()),
            width: 1440,
            height: 900,
            scale: 1,
            scene: DEFAULT_SCENE.into(),
            locale: Locale::En,
            night: false,
            simulate: false,
            mods: None,
            watcher: None,
        }
    }
}

/// One request to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `GET /api/state`.
    State,
    /// `GET /api/hitboxes`.
    Hitboxes,
    /// `GET /api/scenes`.
    Scenes,
    /// `GET /api/frame.png`: the current frame (the server encodes it).
    Frame,
    /// `POST /api/input`: pointer events in physical pixels, at most [`MAX_INPUT_EVENTS`].
    Input(Vec<InputEvent>),
    /// `POST /api/click`.
    Click(ClickTarget),
    /// `POST /api/key`.
    Key(KeyPress),
    /// `POST /api/type`: at most [`MAX_TYPED_CHARS`] characters, one `Char` each.
    Type(String),
    /// `POST /api/action`.
    Action(ApiAction),
    /// Ends the render loop.
    Shutdown,
}

/// The engine's answer to a [`Command`].
#[derive(Clone, Debug)]
pub enum Reply {
    State(Box<StateView>),
    Outcome(Outcome),
    Hitboxes(Vec<Hitbox>),
    Scenes(Vec<SceneInfo>),
    Frame(FrameRef),
    Error(ApiError),
}

/// A finished frame: opaque RGBA8, `width * height * 4` bytes, shared without a copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameRef {
    /// Grows by one with every new picture.
    pub version: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// A mouse button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    #[default]
    Primary,
    Secondary,
    Middle,
}

/// One pointer event, in physical pixels of the frame (the engine divides by the scale).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum InputEvent {
    Move {
        x: f32,
        y: f32,
    },
    Down {
        x: f32,
        y: f32,
        #[serde(default)]
        button: Button,
    },
    Up {
        x: f32,
        y: f32,
        #[serde(default)]
        button: Button,
    },
    /// The pointer left the frame.
    Leave,
    Wheel {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    /// A two-finger pan.
    Pan {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    /// A pinch; `scale` is the factor of this step.
    Pinch {
        x: f32,
        y: f32,
        scale: f32,
    },
}

/// What `POST /api/click` clicks: the first element matching a CSS selector (at its middle), or a point in physical
/// pixels. Both go through the backend's hit-test, as a real press and release would.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClickTarget {
    Selector {
        selector: String,
    },
    Point {
        x: f32,
        y: f32,
        #[serde(default)]
        button: Button,
    },
}

/// A key pressed in the inspector: `key` as the browser's `KeyboardEvent.key` spells it (`a`, `Enter`,
/// `Backspace`, `ArrowLeft`, `Escape`...).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPress {
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub meta: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

fn one() -> u32 {
    1
}

/// `POST /api/action`: what the inspector's sidebar (or an agent) changes directly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum ApiAction {
    /// Shows a scene (a name or an alias); the HUD's own state starts afresh.
    Scene {
        name: String,
    },
    /// Switches the language of the data-driven strings (month names, menu labels, mod names).
    Lang {
        value: Locale,
    },
    /// A new frame size, with the command line's limits; the HUD's own state (open windows) is kept.
    Resize {
        width: u32,
        height: u32,
        #[serde(default = "one")]
        scale: u32,
    },
    /// Runs any call by its public name, refused exactly as a forged template attribute would be.
    Call {
        name: String,
        #[serde(default)]
        args: Vec<Value>,
    },
    Funds {
        balance: i64,
    },
    Population {
        value: i64,
    },
    /// Demand, each -1..=1.
    Rci {
        r: f32,
        c: f32,
        i: f32,
    },
    /// Month 1..=12.
    Date {
        year: i32,
        month: i32,
    },
    /// 0..=3, the same as `sim.setSpeed`.
    Speed {
        value: u8,
    },
    Night {
        on: bool,
    },
    Simulate {
        on: bool,
    },
    ShowFps {
        on: bool,
    },
    /// `horizontal` or `vertical`.
    Layout {
        value: String,
    },
    /// Advances time (animations, tooltips, jobs, the running city) by at most [`MAX_TICK_SECONDS`].
    Tick {
        seconds: f32,
    },
    /// Whether the Giant City mod counts as running (the region offers the mega city conversion).
    LargeCity {
        available: bool,
    },
    /// The next mega city conversion or backup restore fails.
    FailNextJob {
        on: bool,
    },
    /// Reads the theme again now.
    Reload,
}

/// What an input, a click, a key or an action did.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    /// `ui` when the HUD took the event, `game` when it went through to the city.
    pub disposition: &'static str,
    /// The calls it made, as the preview ran them.
    pub calls: Vec<CallLog>,
    /// The frame version after it.
    pub version: u64,
}

/// One call the HUD made and what the preview did with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallLog {
    /// The public name (`sim.setSpeed`).
    pub name: String,
    /// The call as JSON.
    pub args: Value,
    /// Whether the game would run it (false: the game logs it and does nothing, as for `region.act('rename')`).
    pub wired: bool,
    /// What changed, in a few words.
    pub effect: String,
}

/// The theme in use.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeView {
    /// The theme's id (`default`, or the folder theme's own id).
    pub id: String,
    /// `builtin`, `dir` or `mod`.
    pub source: String,
    /// The folder's file name for `dir` and `mod`, empty for a built-in theme.
    pub folder: String,
    /// The folder is watched for changes.
    pub watched: bool,
}

/// The frame's size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeView {
    /// Logical pixels.
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    /// Physical pixels: the frame's own size.
    pub pixel_width: u32,
    pub pixel_height: u32,
}

/// A problem with the theme, a template, a stylesheet or the renderer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorView {
    /// The theme or mod it is in (`renderer` for a stopped renderer, `watcher` for a watcher that gave up).
    pub source: String,
    /// The file, relative to the theme's folder; empty when there is none.
    pub file: String,
    /// 1-based; 0 when unknown.
    pub line: usize,
    pub message: String,
}

impl From<&UiError> for ErrorView {
    fn from(error: &UiError) -> ErrorView {
        ErrorView {
            source: error.source.clone(),
            file: error.file.clone(),
            line: error.line,
            message: error.message.clone(),
        }
    }
}

/// `GET /api/state`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateView {
    pub version: u64,
    /// How many times the theme was read again.
    pub reloads: u64,
    pub scene: String,
    pub theme: ThemeView,
    pub size: SizeView,
    pub locale: Locale,
    pub night: bool,
    pub simulate: bool,
    /// Sass gave up for this process (two runaway compiles): restart the preview to turn it back on.
    pub sass_disabled: bool,
    /// Exactly what the templates read.
    pub snapshot: UiStateSnapshot,
    /// The HUD's own state (`local.*`: open windows, tabs, typed text), once the session exposes it.
    pub local: Option<Map<String, Value>>,
    pub errors: Vec<ErrorView>,
    /// The last [`STATE_LOG_LEN`] calls, oldest first.
    pub log: Vec<CallLog>,
}

/// One element the pointer can act on (`GET /api/hitboxes`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hitbox {
    pub tag: String,
    pub id: String,
    pub class: String,
    pub text: String,
    /// `x, y, width, height` in physical pixels of the frame.
    pub rect: [f32; 4],
    /// The element's actions, one per event, as `event=json`.
    pub actions: Vec<String>,
}

/// One scene the preview can show (`GET /api/scenes`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SceneInfo {
    pub name: String,
    pub aliases: Vec<String>,
    pub title: String,
}

/// A refused command: the HTTP status to answer with and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApiError {
    #[serde(skip)]
    pub status: u16,
    pub error: String,
}

impl ApiError {
    /// 400: the request was understood but refused (an unknown scene, a call that does not pass its checks).
    #[must_use]
    pub fn bad_request(error: impl Into<String>) -> ApiError {
        ApiError { status: 400, error: error.into() }
    }

    /// 404: nothing matches the selector.
    #[must_use]
    pub fn not_found(error: impl Into<String>) -> ApiError {
        ApiError { status: 404, error: error.into() }
    }

    /// 500: the renderer stopped; the engine went back to the last good theme.
    #[must_use]
    pub fn internal(error: impl Into<String>) -> ApiError {
        ApiError { status: 500, error: error.into() }
    }
}

/// What a theme reload found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReloadReport {
    /// How many reloads so far, this one included.
    pub reloads: u64,
    pub errors: Vec<ErrorView>,
    pub sass_disabled: bool,
}

/// What showing one scene found, for the batch report (`report.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SceneReport {
    pub name: String,
    pub errors: Vec<ErrorView>,
    /// The scene's scripted clicks that matched no element.
    pub unmatched: Vec<String>,
    /// The calls its clicks and typing made.
    pub calls: Vec<CallLog>,
}

/// What the server's render loop and the batch mode need from the engine.
pub trait EngineApi {
    /// Answers one command.
    fn handle(&mut self, command: Command) -> Reply;

    /// Advances time by `dt` seconds (capped at 0.1 by the caller): animations, the caret, tooltips, the running
    /// city, the dialogs' jobs. True while something still moves, so the loop should come back soon.
    fn step(&mut self, dt: f32) -> bool;

    /// Asks the watcher whether the theme changed and reads it again when it did, keeping the HUD's own state (an
    /// open menu, a tab, typed text). `Some` after a reload or when the watcher gave up.
    fn poll_watch(&mut self) -> Option<ReloadReport>;

    /// Paints and composites the frame when it is out of date. `Some` with the new frame when it changed.
    fn repaint(&mut self) -> Option<FrameRef>;

    /// The current frame, painted first when out of date.
    fn frame(&mut self) -> FrameRef;

    /// The calls logged since the last drain, oldest first (the server sends them as SSE `log` events).
    fn drain_log(&mut self) -> Vec<CallLog>;

    /// The problems that happened since the last drain and are not theme errors (a stopped renderer, a watcher that
    /// gave up), for SSE `error` events.
    fn drain_errors(&mut self) -> Vec<String>;

    /// What showing the current scene found: its errors, its clicks that matched nothing, the calls it made.
    fn scene_report(&self) -> SceneReport;

    /// Lets the theme's transitions come to rest: 30 steps of 1/30 s, as a batch shot does before painting.
    fn settle(&mut self) {
        for _ in 0..30 {
            self.step(1.0 / 30.0);
        }
    }
}
