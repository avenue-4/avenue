//! Interactive QA mode: `AVENUE_QA_SOCKET=<path>` opens a Unix socket through which a tool (crates/av-qa, docs/QA.md) drives the running game: screenshots, clicks, drags, keys, camera moves, and a look at the visible windows and the city's state.
//! It is tooling, not part of the game. Without the variable nothing here runs (one `Option` test a frame, one atomic load a window-loop pass), and it never starts in a deterministic run.
//! `AVENUE_QA_IDLE_S=<seconds>` (default 1800, 0 for never): with no command for that long the game quits as `quit` does, so a forgotten game does not run on.
//!
//! Protocol: one JSON object per line in, one JSON object per line out, answered in order. Every answer has `"ok"`; a failure has `"error"`.
//! - `{"cmd":"ping"}` -> `{"ok":true,"mode":"boot"|"region"|"city","fps":..,"frame":..}`
//! - `{"cmd":"list_cities"}` -> `{"ok":true,"cities":[{"index":..,"name":..,"established":..}]}` (region screen only)
//! - `{"cmd":"enter_city","index":21}` or `{"cmd":"enter_city","name":"..."}` -> answers once the city view is up
//! - `{"cmd":"wait_frames","count":10}`
//! - `{"cmd":"screenshot","path":"/tmp/shot.png"}` -> `{"ok":true,"path":..,"width":..,"height":..}`: the frame as the window shows it (3D, UI, mod overlays)
//! - `{"cmd":"click","x":400,"y":300,"button":"left"|"right"}`
//! - `{"cmd":"drag","x1":..,"y1":..,"x2":..,"y2":..,"steps":8,"button":"left"}`
//! - `{"cmd":"key","key":"Alt+R"}` ([`parse_key_combo`])
//! - `{"cmd":"zoom","delta":1}`, `{"cmd":"zoom_to","level":3}` (levels 1..6, 1 the farthest)
//! - `{"cmd":"pan","dx":100,"dy":0}` (the view moves right/down by that many screen pixels), `{"cmd":"rotate","dir":"cw"|"ccw"}`
//! - `{"cmd":"inspect_ui"}` -> `{"ok":true,"windows":[{"id":..,"kind":..,"text":..,"tip":..,"rect":[l,t,r,b],"visible":..,"enabled":..,"depth":..}]}`
//! - `{"cmd":"inspect_city"}` -> `{"ok":true,"name":..,"funds":..,"population":..,"date":"Y-M-D","speed":..,"paused":..,"zoom":..,"rotation":..,"camera_pos":[x,y,z],"camera_mode":..,"active_mods":[..]}`
//! - `{"cmd":"city_map","path":"/tmp/map.json"}` -> `{"ok":true,"path":..,"cells":[x,z],"networks":..,"lots":..}`: writes the city's map (terrain, water, zones, networks, lots, data views, the view's ground corners) as JSON, see [`CityMap`]
//! - `{"cmd":"quit"}` -> ends the process without the "save the city?" dialog
//!
//! Coordinates are the game's logical screen pixels, the same as a screenshot's.
//! Mouse and key input enters where the operating system's does: the window thread's input translator ([`apply_pending_inputs`]) turns it into the canvas events of a real mouse or keyboard, which the game thread's pump hands to the window manager. Camera moves are the trackpad gestures of the same queue.
//! The game thread serves the socket once a frame ([`Qa::on_frame`]), so a command that needs several frames (a drag, a city load) answers when its last step is done.

// The socket server is Unix only. Elsewhere nothing reads a command line, so the protocol's parser
// and the commands it builds have no user; they stay compiled so every OS builds and tests them.
#![cfg_attr(not(unix), allow(dead_code))]

pub mod host;
pub mod json;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use av_win::platform::{Gesture, GesturePhase};
use framework::cast::{IntCast, ToFloat};
use json::Value;

/// The environment variable that turns the mode on: the socket's path.
pub const SOCKET_ENV: &str = "AVENUE_QA_SOCKET";
/// The seconds without a command after which the game quits (0: never).
pub const IDLE_ENV: &str = "AVENUE_QA_IDLE_S";
/// The idle quit when [`IDLE_ENV`] is not set.
const DEFAULT_IDLE: Duration = Duration::from_mins(30);

/// Frames between an input reaching the game's event queue and the next step (the pump reads
/// the queue at the start of a frame, so the frame after has seen it).
const SETTLE_FRAMES: u64 = 2;
/// Frames the region or city screen must stay up before it counts as ready.
const STABLE_FRAMES: u32 = 10;
/// Frames a camera step is given before the answer.
const CAMERA_FRAMES: u32 = 4;
/// How long a command may take: a city load is the slow one.
const TIMEOUT: Duration = Duration::from_secs(60);
const ENTER_CITY_TIMEOUT: Duration = Duration::from_secs(600);
/// The zoom levels a command names: 1 (farthest) to 6.
const ZOOM_LEVELS: std::ops::RangeInclusive<i32> = 1..=6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CityRef {
    Index(usize),
    Name(String),
}

/// A key with the modifiers held around it, as scancodes (USB HID usages, what the input
/// translator takes), and the text the key types, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCombo {
    pub modifiers: Vec<u32>,
    pub key: u32,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Ping,
    ListCities,
    EnterCity(CityRef),
    WaitFrames(u32),
    Screenshot(String),
    Click {
        x: i32,
        y: i32,
        button: Button,
    },
    Drag {
        from: (i32, i32),
        to: (i32, i32),
        steps: u32,
        button: Button,
    },
    Key(KeyCombo),
    Zoom(i32),
    ZoomTo(i32),
    Pan {
        dx: i32,
        dy: i32,
    },
    /// Quarter turns: clockwise > 0.
    Rotate(i32),
    /// The HTML HUD's elements matching a CSS selector.
    HudQuery(String),
    /// A left click in the middle of the first HUD element matching a CSS selector.
    HudClick(String),
    InspectUi,
    InspectCity,
    /// Writes the city's map as JSON to this path.
    CityMap(String),
    Quit,
}

const SC_CTRL: u32 = 224;
const SC_SHIFT: u32 = 225;
const SC_ALT: u32 = 226;
const SC_META: u32 = 227;

fn modifier_scancode(name: &str) -> Option<u32> {
    Some(match name {
        "shift" => SC_SHIFT,
        "ctrl" | "control" => SC_CTRL,
        "alt" | "option" => SC_ALT,
        "meta" | "cmd" | "command" | "super" => SC_META,
        _ => return None,
    })
}

/// The scancode of a key name (lower case), and the text it types unshifted.
fn key_scancode(name: &str) -> Option<(u32, Option<char>)> {
    let named = match name {
        "escape" | "esc" => 41,
        "enter" | "return" => 40,
        "backspace" => 42,
        "tab" => 43,
        "delete" | "del" => 76,
        "insert" => 73,
        "home" => 74,
        "end" => 77,
        "pageup" => 75,
        "pagedown" => 78,
        "right" | "arrowright" => 79,
        "left" | "arrowleft" => 80,
        "down" | "arrowdown" => 81,
        "up" | "arrowup" => 82,
        // The keypad's keys: the ones the game's zoom shortcuts name.
        "plus" => 87,
        "minus" => 86,
        _ => 0,
    };
    if named != 0 {
        return Some((named, None));
    }
    let typed = match name {
        "space" => (44, ' '),
        "dash" | "-" => (45, '-'),
        "equal" | "=" => (46, '='),
        "comma" | "," => (54, ','),
        "period" | "." => (55, '.'),
        _ => {
            let b = name.as_bytes();
            if b.len() == 1 && b[0].is_ascii_lowercase() {
                (u32::from(b[0] - b'a') + 4, char::from(b[0]))
            } else if b.len() == 1 && b[0].is_ascii_digit() {
                (if b[0] == b'0' { 39 } else { u32::from(b[0] - b'1') + 30 }, char::from(b[0]))
            } else {
                let f = name.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()).filter(|f| (1..=12).contains(f))?;
                return Some((57 + f, None));
            }
        }
    };
    Some((typed.0, Some(typed.1)))
}

/// `"Alt+R"`, `"Ctrl+Shift+S"`, `"Escape"`, `"F5"`, `"Plus"`: modifiers (`Shift`, `Ctrl`, `Alt`, `Meta`) then one key, any case.
/// Keys: `a`..`z`, `0`..`9`, `F1`..`F12`, `Escape`, `Enter`, `Space`, `Tab`, `Backspace`, `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, the arrows (`Up`, `Down`, `Left`, `Right`), `Plus` and `Minus` (the keypad's), `Dash`, `Equal`, `Comma`, `Period`.
/// A key that types a character carries it as text (upper case with `Shift`), except with `Ctrl` or `Meta` held, as a keyboard sends none then.
pub fn parse_key_combo(spec: &str) -> Result<KeyCombo, String> {
    let lower = spec.trim().to_ascii_lowercase();
    // A lone "+" or a trailing one ("Ctrl++") is the plus key.
    let (mods, key) = match lower.strip_suffix('+') {
        Some(rest) if rest.is_empty() || rest.ends_with('+') => (rest, "plus"),
        _ => lower.rsplit_once('+').map_or(("", lower.as_str()), |(m, k)| (m, k)),
    };
    if key.is_empty() {
        return Err(format!("no key in {spec:?}"));
    }
    let mut modifiers = Vec::new();
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        let sc = modifier_scancode(m).ok_or_else(|| format!("unknown modifier {m:?} in {spec:?}"))?;
        if !modifiers.contains(&sc) {
            modifiers.push(sc);
        }
    }
    let (sc, typed) = key_scancode(key).ok_or_else(|| format!("unknown key {key:?} in {spec:?}"))?;
    let silent = modifiers.contains(&SC_CTRL) || modifiers.contains(&SC_META);
    let text = typed
        .filter(|_| !silent)
        .map(|c| if modifiers.contains(&SC_SHIFT) { c.to_ascii_uppercase().to_string() } else { c.to_string() });
    Ok(KeyCombo { modifiers, key: sc, text })
}

fn int(v: &Value, key: &str) -> Result<i32, String> {
    let n = v.get(key).ok_or_else(|| format!("missing \"{key}\""))?;
    n.as_i64().and_then(|n| i32::try_from(n).ok()).ok_or_else(|| format!("\"{key}\" must be a whole number"))
}

fn button(v: &Value) -> Result<Button, String> {
    match v.get("button").map(|b| b.as_str()) {
        None | Some(Some("left")) => Ok(Button::Left),
        Some(Some("right")) => Ok(Button::Right),
        _ => Err("\"button\" must be \"left\" or \"right\"".into()),
    }
}

/// One line of the protocol as a command.
pub fn parse_command(line: &str) -> Result<Command, String> {
    let v = json::parse(line)?;
    let cmd = v.get("cmd").and_then(Value::as_str).ok_or("missing \"cmd\"")?;
    Ok(match cmd {
        "ping" => Command::Ping,
        "list_cities" => Command::ListCities,
        "enter_city" => match (v.get("index"), v.get("name").and_then(Value::as_str)) {
            (Some(_), _) => {
                Command::EnterCity(CityRef::Index(usize::try_from(int(&v, "index")?).map_err(|_| "negative index")?))
            }
            (None, Some(name)) => Command::EnterCity(CityRef::Name(name.to_owned())),
            (None, None) => return Err("enter_city needs \"index\" or \"name\"".into()),
        },
        "wait_frames" => Command::WaitFrames(u32::try_from(int(&v, "count")?).map_err(|_| "negative count")?),
        "screenshot" => {
            Command::Screenshot(v.get("path").and_then(Value::as_str).ok_or("missing \"path\"")?.to_owned())
        }
        "click" => Command::Click { x: int(&v, "x")?, y: int(&v, "y")?, button: button(&v)? },
        "drag" => Command::Drag {
            from: (int(&v, "x1")?, int(&v, "y1")?),
            to: (int(&v, "x2")?, int(&v, "y2")?),
            steps: match v.get("steps") {
                Some(_) => u32::try_from(int(&v, "steps")?).map_err(|_| "negative steps")?.clamp(1, 240),
                None => 8,
            },
            button: button(&v)?,
        },
        "key" => Command::Key(parse_key_combo(v.get("key").and_then(Value::as_str).ok_or("missing \"key\"")?)?),
        "zoom" => Command::Zoom(int(&v, "delta")?.clamp(-5, 5)),
        "zoom_to" => {
            let level = int(&v, "level")?;
            if !ZOOM_LEVELS.contains(&level) {
                return Err(format!("\"level\" must be {}..{}", ZOOM_LEVELS.start(), ZOOM_LEVELS.end()));
            }
            Command::ZoomTo(level)
        }
        "pan" => Command::Pan { dx: int(&v, "dx")?, dy: int(&v, "dy")? },
        "rotate" => match v.get("dir").and_then(Value::as_str) {
            Some("cw") => Command::Rotate(1),
            Some("ccw") => Command::Rotate(-1),
            _ => return Err("\"dir\" must be \"cw\" or \"ccw\"".into()),
        },
        "hud_query" | "hud_click" => {
            let selector = v.get("selector").and_then(Value::as_str).filter(|s| !s.trim().is_empty());
            let selector = selector.ok_or("missing \"selector\"")?.to_owned();
            if cmd == "hud_query" { Command::HudQuery(selector) } else { Command::HudClick(selector) }
        }
        "inspect_ui" => Command::InspectUi,
        "inspect_city" => Command::InspectCity,
        "city_map" => Command::CityMap(v.get("path").and_then(Value::as_str).ok_or("missing \"path\"")?.to_owned()),
        "quit" => Command::Quit,
        other => return Err(format!("unknown command {other:?}")),
    })
}

/// One input event for the window thread's translator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Move(i32, i32),
    Button { button: Button, down: bool },
    Key { scancode: u32, down: bool, text: Option<String> },
}

/// Which screen the game shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Boot,
    Region,
    City,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Boot => "boot",
            Mode::Region => "region",
            Mode::City => "city",
        }
    }
}

/// A window of the live window tree, in screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNode {
    pub id: u32,
    /// The window's control kind (`button`, `text_edit`, ...; `window` for a plain one).
    pub kind: String,
    /// The caption.
    pub text: String,
    /// A button's tooltip (what names an icon button).
    pub tip: String,
    /// Left, top, right, bottom.
    pub rect: [i32; 4],
    pub visible: bool,
    pub enabled: bool,
    /// 0 for the main window, 1 for its children, and so on; a child follows its parent.
    pub depth: u32,
}

/// The `windows` array of `inspect_ui`.
pub fn ui_json(nodes: &[UiNode]) -> Value {
    Value::Arr(
        nodes
            .iter()
            .map(|n| {
                Value::obj([
                    ("id", Value::num(n.id)),
                    ("kind", Value::str(n.kind.as_str())),
                    ("text", Value::str(n.text.as_str())),
                    ("tip", Value::str(n.tip.as_str())),
                    ("rect", Value::Arr(n.rect.iter().map(|&v| Value::num(v)).collect())),
                    ("visible", Value::Bool(n.visible)),
                    ("enabled", Value::Bool(n.enabled)),
                    ("depth", Value::num(n.depth)),
                ])
            })
            .collect(),
    )
}

/// One element of the HTML HUD, as `hud_query` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HudNode {
    pub tag: String,
    pub id: String,
    pub class: String,
    pub text: String,
    /// Left, top, right, bottom, in the screen's logical pixels (what `click` takes).
    pub rect: [i32; 4],
    /// The element's actions, one per event, as `event=json`.
    pub actions: Vec<String>,
}

impl HudNode {
    /// The point a click on the element goes to; None for an element with no area.
    pub fn center(&self) -> Option<(i32, i32)> {
        let [l, t, r, b] = self.rect;
        (r > l && b > t).then(|| (l + (r - l) / 2, t + (b - t) / 2))
    }
}

/// What `hud_query` answers: the HUD's status and the matching elements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HudInfo {
    pub theme: String,
    pub backend: String,
    /// The HUD layer's size in physical pixels, and how many of them a logical pixel takes.
    pub size: (u32, u32),
    pub scale: u32,
    /// How many times the HUD's tree was rendered.
    pub renders: u64,
    pub errors: Vec<String>,
    /// Frames the HUD was updated in, how many painted, and the mean cost in microseconds of a frame's update
    /// and of a paint.
    pub frames: u64,
    pub paints: u64,
    pub update_us: u64,
    pub paint_us: u64,
    pub nodes: Vec<HudNode>,
}

impl HudInfo {
    fn json(&self) -> Vec<(String, Value)> {
        let nodes = self
            .nodes
            .iter()
            .map(|n| {
                Value::obj([
                    ("tag", Value::str(n.tag.as_str())),
                    ("id", Value::str(n.id.as_str())),
                    ("class", Value::str(n.class.as_str())),
                    ("text", Value::str(n.text.as_str())),
                    ("rect", Value::Arr(n.rect.iter().map(|&v| Value::num(v)).collect())),
                    ("actions", Value::Arr(n.actions.iter().map(|a| Value::str(a.as_str())).collect())),
                ])
            })
            .collect();
        vec![
            ("theme".to_owned(), Value::str(self.theme.as_str())),
            ("backend".to_owned(), Value::str(self.backend.as_str())),
            ("size".to_owned(), Value::Arr(vec![Value::num(self.size.0), Value::num(self.size.1)])),
            ("scale".to_owned(), Value::num(self.scale)),
            ("renders".to_owned(), Value::Num(self.renders.to_f64_lossy())),
            ("errors".to_owned(), Value::Arr(self.errors.iter().map(|e| Value::str(e.as_str())).collect())),
            ("frames".to_owned(), Value::Num(self.frames.to_f64_lossy())),
            ("paints".to_owned(), Value::Num(self.paints.to_f64_lossy())),
            ("update_us".to_owned(), Value::Num(self.update_us.to_f64_lossy())),
            ("paint_us".to_owned(), Value::Num(self.paint_us.to_f64_lossy())),
            ("nodes".to_owned(), Value::Arr(nodes)),
        ]
    }
}

/// What `inspect_city` answers.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CityInfo {
    pub name: String,
    pub funds: i64,
    pub population: i32,
    /// Year, month, day.
    pub date: (i32, i32, i32),
    pub speed: i32,
    pub paused: bool,
    /// 1 (farthest) to 6.
    pub zoom: i32,
    /// The quarter turn of the view, 0..3.
    pub rotation: i32,
    pub camera_pos: [f32; 3],
    pub camera_mode: String,
    pub active_mods: Vec<String>,
}

impl CityInfo {
    fn json(&self) -> Vec<(String, Value)> {
        let Value::Obj(members) = Value::obj([
            ("name", Value::str(self.name.as_str())),
            ("funds", Value::Num(self.funds.to_f64_lossy())),
            ("population", Value::num(self.population)),
            ("date", Value::str(format!("{}-{:02}-{:02}", self.date.0, self.date.1, self.date.2))),
            ("speed", Value::num(self.speed)),
            ("paused", Value::Bool(self.paused)),
            ("zoom", Value::num(self.zoom)),
            ("rotation", Value::num(self.rotation)),
            ("camera_pos", Value::Arr(self.camera_pos.iter().map(|&v| Value::num(v)).collect())),
            ("camera_mode", Value::str(self.camera_mode.as_str())),
            ("active_mods", Value::Arr(self.active_mods.iter().map(|m| Value::str(m.as_str())).collect())),
        ]) else {
            unreachable!("Value::obj makes an object")
        };
        members
    }
}

/// The map `city_map` writes: the city read cell by cell (shared with the HTML HUD's minimap).
pub use avenue::map_data::CityMap;

/// A float with one decimal, the precision the map needs.
fn tenths(v: f32) -> Value {
    Value::Num((f64::from(v) * 10.0).round() / 10.0)
}

/// The JSON form of a [`CityMap`], as `city_map` writes it.
pub trait CityMapJson {
    /// The map as one JSON object: compact rows (`[x, z, kind, edges]` a network piece, `[x1, z1, x2, z2, zone,
    /// wealth, state, built, kind]` a lot) and flat grids.
    fn json(&self) -> Value;
    /// Writes [`CityMapJson::json`] to `path`.
    fn write(&self, path: &str) -> Result<(), String>;
}

impl CityMapJson for CityMap {
    fn json(&self) -> Value {
        let grid = |values: &[f32]| Value::Arr(values.iter().map(|&v| tenths(v)).collect());
        let networks = self
            .networks
            .iter()
            .map(|n| Value::Arr(vec![Value::num(n.x), Value::num(n.z), Value::num(n.kind), Value::num(n.edges)]))
            .collect();
        let lots = self
            .lots
            .iter()
            .map(|l| {
                let mut row: Vec<Value> = l.rect.iter().map(|&v| Value::num(v)).collect();
                row.extend([
                    Value::num(l.zone),
                    Value::num(l.wealth),
                    Value::num(l.state),
                    Value::Bool(l.built),
                    Value::str(l.kind),
                ]);
                Value::Arr(row)
            })
            .collect();
        let layers = self
            .layers
            .iter()
            .map(|l| {
                Value::obj([
                    ("name", Value::str(l.name.as_str())),
                    ("tracts", Value::Arr(vec![Value::num(l.tracts.0), Value::num(l.tracts.1)])),
                    ("values", Value::Arr(l.values.iter().map(|&v| Value::num(v)).collect())),
                ])
            })
            .collect();
        let view = self.view.map_or(Value::Null, |corners| {
            Value::Arr(corners.iter().map(|c| Value::Arr(vec![tenths(c[0]), tenths(c[1])])).collect())
        });
        Value::obj([
            ("name", Value::str(self.name.as_str())),
            ("cells", Value::Arr(vec![Value::num(self.cells.0), Value::num(self.cells.1)])),
            ("size", Value::Arr(vec![tenths(self.size.0), tenths(self.size.1)])),
            ("seaLevel", tenths(self.sea_level)),
            ("rotation", Value::num(self.rotation)),
            ("zoom", Value::num(self.zoom)),
            ("altitude", grid(&self.altitude)),
            ("water", grid(&self.water)),
            ("zones", Value::Arr(self.zones.iter().map(|&v| Value::num(v)).collect())),
            ("networks", Value::Arr(networks)),
            ("lots", Value::Arr(lots)),
            ("layers", Value::Arr(layers)),
            ("view", view),
        ])
    }

    fn write(&self, path: &str) -> Result<(), String> {
        std::fs::write(path, self.json().to_string()).map_err(|e| format!("{path}: {e}"))
    }
}

/// A city of the region screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CityEntry {
    pub index: usize,
    pub name: String,
    pub established: bool,
}

/// What the scheduler needs of the running game (`host.rs` on the real one, a fake in the tests).
pub trait Host {
    fn mode(&self) -> Mode;
    /// Writes the current frame as a PNG; its width and height.
    fn screenshot(&self, path: &str) -> Result<(u32, u32), String>;
    fn cities(&self) -> Vec<CityEntry>;
    /// Starts loading the region's city `index`.
    fn enter_city(&self, index: usize) -> Result<(), String>;
    /// Hands one input event to the window thread.
    fn inject(&self, input: Input);
    /// How many injected events the window thread has put on the game's event queue.
    fn injected(&self) -> u64;
    /// Puts a camera gesture on the game's event queue.
    fn gesture(&self, gesture: Gesture);
    /// The center of the city view on screen, the point camera gestures act at; an error when
    /// the view would not take a gesture there (no city, a modal dialog, a panel over the center).
    fn view_center(&self) -> Result<(i32, i32), String>;
    fn ui(&self) -> Vec<UiNode>;
    fn city(&self) -> Option<CityInfo>;
    /// The HTML HUD's status and its elements matching a CSS selector; an error when the HUD is not up.
    fn hud(&self, _selector: &str) -> Result<HudInfo, String> {
        Err("this build has no HTML HUD (build avenue with --features blitz-ui)".into())
    }
    /// The city's map; an error when no city is up. The default reads the running game
    /// ([`avenue::map_data::read`]).
    fn city_map(&self) -> Result<CityMap, String> {
        avenue::map_data::read()
    }
    fn quit(&self);
}

/// A command from a connection, and where its answer line goes.
pub struct Request {
    pub command: Command,
    pub reply: Sender<String>,
}

#[derive(Debug)]
enum Step {
    Input(Input),
    Gesture(Gesture),
    Frames(u32),
    AwaitMode(Mode),
    EnterCity(CityRef),
    Finish(Finish),
}

/// What the answer carries besides `"ok"`.
#[derive(Debug)]
enum Finish {
    Plain,
    Ping,
    Cities,
    Screenshot(String),
    Ui,
    City,
    Camera,
    Hud(String),
    CityMap(String),
    Quit,
}

#[derive(Debug, Clone, Copy)]
enum Wait {
    None,
    /// Until this frame.
    Frame(u64),
    /// Until the window thread has injected this many events.
    Injected(u64),
    /// Until the screen has been this one for [`STABLE_FRAMES`] frames; the count so far.
    Mode(Mode, u32),
}

struct Job {
    steps: VecDeque<Step>,
    reply: Sender<String>,
    started: Instant,
    timeout: Duration,
}

/// The game thread's half: takes the commands and runs them a step a frame.
pub struct Qa {
    requests: Receiver<Request>,
    job: RefCell<Option<Job>>,
    wait: Cell<Wait>,
    frame: Cell<u64>,
    /// Events handed to [`Host::inject`] so far.
    sent: Cell<u64>,
    /// When the last frames started, newest last (the `fps` of `ping`).
    frame_times: RefCell<VecDeque<Instant>>,
    /// How long the game may go without a command before it quits; `None`: never.
    idle: Option<Duration>,
    /// When the last command was answered (or the mode started).
    last_command: Cell<Instant>,
    /// The idle quit was asked.
    idle_quit: Cell<bool>,
}

fn error_line(message: &str) -> String {
    Value::obj([("ok", Value::Bool(false)), ("error", Value::str(message))]).to_string()
}

fn ok_line(extra: Vec<(String, Value)>) -> String {
    let mut members = vec![("ok".to_owned(), Value::Bool(true))];
    members.extend(extra);
    Value::Obj(members).to_string()
}

fn click_inputs(steps: &mut VecDeque<Step>, button: Button, path: &[(i32, i32)]) {
    let Some((&first, rest)) = path.split_first() else { return };
    steps.push_back(Step::Input(Input::Move(first.0, first.1)));
    steps.push_back(Step::Input(Input::Button { button, down: true }));
    for &(x, y) in rest {
        steps.push_back(Step::Input(Input::Move(x, y)));
    }
    steps.push_back(Step::Input(Input::Button { button, down: false }));
}

/// The points of a drag after its start: `steps` moves ending exactly on `to`.
fn drag_path(from: (i32, i32), to: (i32, i32), steps: u32) -> Vec<(i32, i32)> {
    let n = i64::from(steps.max(1));
    let lerp = |a: i32, b: i32, i: i64| (i64::from(a) + (i64::from(b) - i64::from(a)) * i / n).trunc::<i32>();
    (1..=n).map(|i| (lerp(from.0, to.0, i), lerp(from.1, to.1, i))).collect()
}

impl Qa {
    /// The game thread's half; with `idle`, the game quits after that long without a command.
    pub fn new(requests: Receiver<Request>, idle: Option<Duration>) -> Qa {
        Qa {
            requests,
            job: RefCell::new(None),
            wait: Cell::new(Wait::None),
            frame: Cell::new(0),
            sent: Cell::new(0),
            frame_times: RefCell::new(VecDeque::new()),
            idle,
            last_command: Cell::new(Instant::now()),
            idle_quit: Cell::new(false),
        }
    }

    /// Asks the game to quit once no command came for the idle time (none running either).
    fn quit_when_idle(&self, host: &dyn Host) {
        let Some(idle) = self.idle else { return };
        if self.idle_quit.get() || self.last_command.get().elapsed() < idle {
            return;
        }
        self.idle_quit.set(true);
        avenue::log_line!("avenue: qa: no command for {} s, quitting", idle.as_secs());
        host.quit();
    }

    /// Frames a second over the last frames.
    fn fps(&self) -> f64 {
        let t = self.frame_times.borrow();
        match (t.front(), t.back()) {
            (Some(a), Some(b)) if t.len() > 1 => {
                let secs = (*b - *a).as_secs_f64();
                if secs > 0.0 { (t.len() - 1).to_f64_lossy() / secs } else { 0.0 }
            }
            _ => 0.0,
        }
    }

    /// Once a frame on the game thread, after the frame was committed: starts the next command
    /// when none runs and takes the running one as far as it goes this frame.
    pub fn on_frame(&self, host: &dyn Host) {
        self.frame.set(self.frame.get() + 1);
        {
            let mut t = self.frame_times.borrow_mut();
            t.push_back(Instant::now());
            if t.len() > 60 {
                t.pop_front();
            }
        }
        loop {
            if self.job.borrow().is_none() {
                let Ok(request) = self.requests.try_recv() else {
                    self.quit_when_idle(host);
                    return;
                };
                match Self::plan(&request.command, host) {
                    Ok(steps) => {
                        let timeout =
                            if matches!(request.command, Command::EnterCity(_)) { ENTER_CITY_TIMEOUT } else { TIMEOUT };
                        *self.job.borrow_mut() =
                            Some(Job { steps, reply: request.reply, started: Instant::now(), timeout });
                        self.wait.set(Wait::None);
                    }
                    Err(e) => {
                        let _ = request.reply.send(error_line(&e));
                        continue;
                    }
                }
            }
            // A command runs: the idle time starts again once it is answered.
            self.last_command.set(Instant::now());
            if !self.advance(host) {
                return;
            }
        }
    }

    /// The steps of a command.
    fn plan(command: &Command, host: &dyn Host) -> Result<VecDeque<Step>, String> {
        let mut steps = VecDeque::new();
        let mut finish = Finish::Plain;
        let camera_point = || host.view_center();
        match command {
            Command::Ping => finish = Finish::Ping,
            Command::ListCities => finish = Finish::Cities,
            Command::EnterCity(city) => {
                if host.mode() == Mode::City {
                    return Err("already in a city".into());
                }
                steps.push_back(Step::AwaitMode(Mode::Region));
                steps.push_back(Step::EnterCity(city.clone()));
                steps.push_back(Step::AwaitMode(Mode::City));
                finish = Finish::Ping;
            }
            Command::WaitFrames(n) => steps.push_back(Step::Frames(*n)),
            Command::Screenshot(path) => finish = Finish::Screenshot(path.clone()),
            Command::Click { x, y, button } => click_inputs(&mut steps, *button, &[(*x, *y)]),
            Command::Drag { from, to, steps: n, button } => {
                let mut path = vec![*from];
                path.extend(drag_path(*from, *to, *n));
                click_inputs(&mut steps, *button, &path);
            }
            Command::Key(combo) => {
                for &m in &combo.modifiers {
                    steps.push_back(Step::Input(Input::Key { scancode: m, down: true, text: None }));
                }
                steps.push_back(Step::Input(Input::Key { scancode: combo.key, down: true, text: combo.text.clone() }));
                steps.push_back(Step::Input(Input::Key { scancode: combo.key, down: false, text: None }));
                for &m in combo.modifiers.iter().rev() {
                    steps.push_back(Step::Input(Input::Key { scancode: m, down: false, text: None }));
                }
            }
            Command::Zoom(_) | Command::ZoomTo(_) => {
                let (x, y) = camera_point()?;
                let delta = match command {
                    Command::ZoomTo(level) => level - host.city().ok_or("no city")?.zoom,
                    Command::Zoom(delta) => *delta,
                    _ => 0,
                };
                // One level a gesture, as the view takes a pinch.
                for _ in 0..delta.unsigned_abs() {
                    steps.push_back(Step::Gesture(Gesture::Zoom { x, y, steps: delta.signum() }));
                    steps.push_back(Step::Frames(CAMERA_FRAMES));
                }
                finish = Finish::Camera;
            }
            Command::Pan { dx, dy } => {
                let (x, y) = camera_point()?;
                // The gesture moves the ground with the fingers; the view goes the other way.
                let scroll = |dx: i32, dy: i32, phase| {
                    Step::Gesture(Gesture::Scroll { x, y, key_flags: 0, dx: f64::from(-dx), dy: f64::from(-dy), phase })
                };
                steps.push_back(scroll(0, 0, GesturePhase::Started));
                steps.push_back(scroll(*dx, *dy, GesturePhase::Moved));
                steps.push_back(scroll(0, 0, GesturePhase::Ended));
                steps.push_back(Step::Frames(CAMERA_FRAMES));
                finish = Finish::Camera;
            }
            Command::Rotate(turns) => {
                let (x, y) = camera_point()?;
                // The gesture counts counter-clockwise turns.
                steps.push_back(Step::Gesture(Gesture::Rotate { x, y, steps: -turns }));
                steps.push_back(Step::Frames(CAMERA_FRAMES));
                finish = Finish::Camera;
            }
            Command::HudQuery(selector) => finish = Finish::Hud(selector.clone()),
            Command::HudClick(selector) => {
                // The click is real input at the element's middle: it goes through the window manager's hit
                // test like a player's, so it also proves that the HUD takes the mouse there.
                let nodes = host.hud(selector)?.nodes;
                let point = nodes.iter().find_map(HudNode::center);
                let point = point.ok_or_else(|| format!("no HUD element with an area matches {selector:?}"))?;
                click_inputs(&mut steps, Button::Left, &[point]);
                steps.push_back(Step::Frames(CAMERA_FRAMES));
                finish = Finish::Hud(selector.clone());
            }
            Command::InspectUi => finish = Finish::Ui,
            Command::InspectCity => finish = Finish::City,
            Command::CityMap(path) => finish = Finish::CityMap(path.clone()),
            Command::Quit => finish = Finish::Quit,
        }
        steps.push_back(Step::Finish(finish));
        Ok(steps)
    }

    /// Runs the job's steps until one has to wait for a later frame (false) or the job has
    /// answered (true).
    fn advance(&self, host: &dyn Host) -> bool {
        let fail = |message: &str| {
            if let Some(job) = self.job.borrow_mut().take() {
                let _ = job.reply.send(error_line(message));
            }
            true
        };
        loop {
            let (expired, connected) = match self.job.borrow().as_ref() {
                Some(job) => (job.started.elapsed() > job.timeout, true),
                None => (false, false),
            };
            if !connected {
                return true;
            }
            match self.wait.get() {
                Wait::None => {}
                Wait::Frame(f) if self.frame.get() >= f => self.wait.set(Wait::None),
                Wait::Injected(n) if host.injected() >= n => {
                    self.wait.set(Wait::Frame(self.frame.get() + SETTLE_FRAMES));
                    continue;
                }
                Wait::Mode(mode, seen) => {
                    if host.mode() == mode {
                        if seen + 1 >= STABLE_FRAMES {
                            self.wait.set(Wait::None);
                            continue;
                        }
                        self.wait.set(Wait::Mode(mode, seen + 1));
                    } else {
                        self.wait.set(Wait::Mode(mode, 0));
                    }
                    if expired {
                        return fail(&format!("timed out waiting for the {} screen", mode.name()));
                    }
                    return false;
                }
                Wait::Frame(_) | Wait::Injected(_) => {
                    if expired {
                        return fail("timed out");
                    }
                    return false;
                }
            }
            let Some(step) = self.job.borrow_mut().as_mut().and_then(|j| j.steps.pop_front()) else {
                return fail("command ended without an answer");
            };
            match step {
                Step::Input(input) => {
                    self.sent.set(self.sent.get() + 1);
                    host.inject(input);
                    self.wait.set(Wait::Injected(self.sent.get()));
                }
                Step::Gesture(g) => {
                    host.gesture(g);
                    self.wait.set(Wait::Frame(self.frame.get() + SETTLE_FRAMES));
                }
                Step::Frames(n) => self.wait.set(Wait::Frame(self.frame.get() + u64::from(n))),
                Step::AwaitMode(mode) => self.wait.set(Wait::Mode(mode, 0)),
                Step::EnterCity(city) => {
                    let cities = host.cities();
                    let index = match &city {
                        CityRef::Index(i) => Some(*i),
                        CityRef::Name(name) => {
                            cities.iter().find(|c| c.name.eq_ignore_ascii_case(name)).map(|c| c.index)
                        }
                    };
                    let entered = match index {
                        Some(i) if i < cities.len() => host.enter_city(i),
                        _ => Err(format!("no such city {city:?} ({} in the region)", cities.len())),
                    };
                    if let Err(e) = entered {
                        return fail(&e);
                    }
                }
                Step::Finish(finish) => {
                    let line = self.answer(&finish, host);
                    if let Some(job) = self.job.borrow_mut().take() {
                        let _ = job.reply.send(line);
                    }
                    if matches!(finish, Finish::Quit) {
                        host.quit();
                    }
                    return true;
                }
            }
        }
    }

    fn answer(&self, finish: &Finish, host: &dyn Host) -> String {
        let status = || {
            vec![
                ("mode".to_owned(), Value::str(host.mode().name())),
                ("fps".to_owned(), Value::Num((self.fps() * 10.0).round() / 10.0)),
                ("frame".to_owned(), Value::Num(self.frame.get().to_f64_lossy())),
            ]
        };
        match finish {
            Finish::Plain | Finish::Quit => ok_line(Vec::new()),
            Finish::Ping => ok_line(status()),
            Finish::Cities => {
                if host.mode() != Mode::Region {
                    return error_line("the cities are listed on the region screen only");
                }
                let cities = host
                    .cities()
                    .iter()
                    .map(|c| {
                        Value::obj([
                            ("index", Value::Num(c.index.to_f64_lossy())),
                            ("name", Value::str(c.name.as_str())),
                            ("established", Value::Bool(c.established)),
                        ])
                    })
                    .collect();
                ok_line(vec![("cities".to_owned(), Value::Arr(cities))])
            }
            Finish::Screenshot(path) => match host.screenshot(path) {
                Ok((w, h)) => ok_line(vec![
                    ("path".to_owned(), Value::str(path.as_str())),
                    ("width".to_owned(), Value::num(w)),
                    ("height".to_owned(), Value::num(h)),
                ]),
                Err(e) => error_line(&e),
            },
            Finish::Ui => {
                let mut members = status();
                members.push(("windows".to_owned(), ui_json(&host.ui())));
                ok_line(members)
            }
            Finish::City => match host.city() {
                Some(city) => ok_line(city.json()),
                None => error_line("no city (enter a city first)"),
            },
            Finish::Hud(selector) => match host.hud(selector) {
                Ok(hud) => ok_line(hud.json()),
                Err(e) => error_line(&e),
            },
            Finish::CityMap(path) => match host.city_map().and_then(|map| map.write(path).map(|()| map)) {
                Ok(map) => ok_line(vec![
                    ("path".to_owned(), Value::str(path.as_str())),
                    ("cells".to_owned(), Value::Arr(vec![Value::num(map.cells.0), Value::num(map.cells.1)])),
                    ("networks".to_owned(), Value::Num(map.networks.len().to_f64_lossy())),
                    ("lots".to_owned(), Value::Num(map.lots.len().to_f64_lossy())),
                ]),
                Err(e) => error_line(&e),
            },
            Finish::Camera => match host.city() {
                Some(city) => ok_line(vec![
                    ("zoom".to_owned(), Value::num(city.zoom)),
                    ("rotation".to_owned(), Value::num(city.rotation)),
                    ("camera_pos".to_owned(), Value::Arr(city.camera_pos.iter().map(|&v| Value::num(v)).collect())),
                ]),
                None => error_line("no city (enter a city first)"),
            },
        }
    }
}

// The window thread's side: the injected input and the quit request. Statics, as the two threads
// share nothing else; untouched (one atomic load a pass) while the mode is off.

static INPUTS: Mutex<Vec<Input>> = Mutex::new(Vec::new());
static INPUTS_PENDING: AtomicBool = AtomicBool::new(false);
static INPUTS_APPLIED: AtomicU64 = AtomicU64::new(0);
static QUIT: AtomicBool = AtomicBool::new(false);

/// Game thread: queues one input event for the window thread.
pub fn push_input(input: Input) {
    INPUTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(input);
    INPUTS_PENDING.store(true, Ordering::Release);
}

/// Game thread: how many queued events the window thread has applied.
pub fn inputs_applied() -> u64 {
    INPUTS_APPLIED.load(Ordering::Acquire)
}

/// Game thread: asks the window thread to quit the game as an automated run does.
pub fn request_quit() {
    QUIT.store(true, Ordering::Release);
}

/// Window thread: whether `quit` was asked.
pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Acquire)
}

/// Window thread, once a loop pass: gives each queued input event to `apply` (the input
/// translator), in order, and counts it as applied.
pub fn apply_pending_inputs(mut apply: impl FnMut(&Input)) {
    if !INPUTS_PENDING.swap(false, Ordering::AcqRel) {
        return;
    }
    let inputs = std::mem::take(&mut *INPUTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    for input in &inputs {
        apply(input);
        INPUTS_APPLIED.fetch_add(1, Ordering::AcqRel);
    }
}

/// Starts the mode when `AVENUE_QA_SOCKET` names a socket path and the run is not deterministic:
/// binds the socket and returns the game thread's half. `None` (and nothing started) otherwise.
pub fn start_from_env() -> Option<Qa> {
    let path = std::env::var_os(SOCKET_ENV).filter(|p| !p.is_empty())?;
    if framework::clock::deterministic() {
        avenue::log_line!("avenue: qa: {SOCKET_ENV} ignored in a deterministic run");
        return None;
    }
    let idle = match std::env::var(IDLE_ENV).ok().map(|s| s.trim().parse::<u64>()) {
        None => Some(DEFAULT_IDLE),
        Some(Ok(0)) => None,
        Some(Ok(secs)) => Some(Duration::from_secs(secs)),
        Some(Err(_)) => {
            avenue::log_line!("avenue: qa: {IDLE_ENV} is not a number of seconds; {} s", DEFAULT_IDLE.as_secs());
            Some(DEFAULT_IDLE)
        }
    };
    let (tx, rx) = std::sync::mpsc::channel();
    match server::listen(std::path::Path::new(&path), tx) {
        Ok(()) => {
            avenue::log_line!("avenue: qa: listening on {}", std::path::Path::new(&path).display());
            Some(Qa::new(rx, idle))
        }
        Err(e) => {
            avenue::log_line!("avenue: qa: {} not opened: {e}", std::path::Path::new(&path).display());
            None
        }
    }
}

#[cfg(unix)]
mod server {
    use super::{Request, error_line, parse_command};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::mpsc::Sender;

    /// Binds the socket (a stale file of an earlier run is replaced) and accepts connections on
    /// a thread of its own, each served by its own thread.
    pub fn listen(path: &std::path::Path, requests: Sender<Request>) -> std::io::Result<()> {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path)?;
        std::thread::Builder::new().name("qa-socket".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let requests = requests.clone();
                let _ =
                    std::thread::Builder::new().name("qa-connection".into()).spawn(move || serve(&stream, &requests));
            }
        })?;
        Ok(())
    }

    /// One connection: a command a line, each answered before the next is read.
    fn serve(stream: &UnixStream, requests: &Sender<Request>) {
        let mut out = stream;
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            if line.trim().is_empty() {
                continue;
            }
            let answer = match parse_command(&line) {
                Err(e) => error_line(&e),
                Ok(command) => {
                    let (reply, answer) = std::sync::mpsc::channel();
                    if requests.send(Request { command, reply }).is_err() {
                        error_line("the game is shutting down")
                    } else {
                        // The game thread answers at a frame; a dropped sender means it ended.
                        answer.recv().unwrap_or_else(|_| error_line("the game ended before answering"))
                    }
                }
            };
            if out.write_all(answer.as_bytes()).and_then(|()| out.write_all(b"\n")).is_err() {
                return;
            }
        }
    }
}

#[cfg(not(unix))]
mod server {
    /// Unix sockets only: the mode stays off elsewhere.
    pub fn listen(_path: &std::path::Path, _requests: std::sync::mpsc::Sender<super::Request>) -> std::io::Result<()> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "the QA socket needs a Unix platform"))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod city_map_tests {
    use super::json::Value;
    use super::{CityMap, CityMapJson, Command, parse_command};
    use avenue::map_data::{LotInfo, MapLayer, NetworkPiece};

    /// `city_map` names the file the map goes to; without one there is nothing to write.
    #[test]
    fn city_map_takes_the_output_path() {
        assert_eq!(
            parse_command(r#"{"cmd":"city_map","path":"/tmp/map.json"}"#),
            Ok(Command::CityMap("/tmp/map.json".into()))
        );
        assert!(parse_command(r#"{"cmd":"city_map"}"#).unwrap_err().contains("path"));
    }

    fn sample() -> CityMap {
        CityMap {
            name: "Big City".into(),
            cells: (2, 1),
            size: (32.0, 16.0),
            sea_level: 250.0,
            rotation: 1,
            zoom: 3,
            altitude: vec![251.04, 252.96, 250.0, 249.5, 260.25, 261.0],
            water: vec![0.0; 6],
            zones: vec![1, 0],
            networks: vec![NetworkPiece { x: 1, z: 0, kind: 3, edges: 0x0200_0200 }],
            lots: vec![LotInfo { rect: [0, 0, 0, 0], zone: 1, wealth: 2, state: 1, built: true, kind: "" }],
            layers: vec![MapLayer { name: "Crime".into(), tracts: (1, 1), values: vec![17] }],
            view: Some([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0], [7.25, 8.0]]),
        }
    }

    /// The JSON keeps grids flat (a row of x for each z), rounds floats to tenths and writes pieces and lots as
    /// compact rows, so a 256x256 city stays a few megabytes.
    #[test]
    fn the_map_is_flat_rows_rounded_to_tenths() {
        let v = sample().json();
        let nums = |key: &str| match v.get(key) {
            Some(Value::Arr(items)) => items.iter().map(|i| i.as_f64().unwrap()).collect::<Vec<_>>(),
            other => panic!("{key}: {other:?}"),
        };
        assert_eq!(nums("cells"), [2.0, 1.0]);
        assert_eq!(nums("altitude"), [251.0, 253.0, 250.0, 249.5, 260.3, 261.0]);
        assert_eq!(nums("zones"), [1.0, 0.0]);
        assert_eq!(v.get("seaLevel").and_then(Value::as_f64), Some(250.0));
        assert_eq!(v.get("networks").unwrap().to_string(), format!("[[1,0,3,{}]]", 0x0200_0200));
        assert_eq!(v.get("lots").unwrap().to_string(), r#"[[0,0,0,0,1,2,1,true,""]]"#);
        assert_eq!(v.get("layers").unwrap().to_string(), r#"[{"name":"Crime","tracts":[1,1],"values":[17]}]"#);
        assert_eq!(v.get("view").unwrap().to_string(), "[[1,2],[3,4],[5,6],[7.3,8]]");
        let none = CityMap { view: None, ..sample() };
        assert_eq!(none.json().get("view"), Some(&Value::Null));
    }

    /// `write` puts the JSON in the file and names the file in its error.
    #[test]
    fn the_map_is_written_to_the_path() {
        let dir = std::env::temp_dir().join(format!("qa-city-map-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("map.json");
        let path = path.to_str().unwrap();
        sample().write(path).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(super::json::parse(&text).unwrap(), sample().json());
        std::fs::remove_dir_all(&dir).unwrap();
        let missing = format!("{}/nowhere/map.json", dir.display());
        assert!(sample().write(&missing).unwrap_err().starts_with(&missing));
    }
}
