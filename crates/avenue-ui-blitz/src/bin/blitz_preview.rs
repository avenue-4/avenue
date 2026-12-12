//! Renders the HUD of a theme to PNG files without the game: no game data, no window, no GPU.
//!
//! ```text
//! cargo run -p avenue-ui-blitz --bin blitz-preview -- --scene all --out shots/
//! cargo run -p avenue-ui-blitz --bin blitz-preview -- --scene tray-terraform --watch crates/avenue-ui/assets/themes/console --serve
//! ```
//!
//! Every scene is the Console's sample state (the one its tests use) put in a given moment of play: a new city before
//! it is founded, a city in Mayor mode, a build menu open, the vertical layout, the region, the region with a mod's
//! button on its strip, a region that is one mega city, the options window on each of its tabs (the Mods tab also
//! with another mod chosen and with a quantity being typed). The pictures the game
//! would draw into the holes of the layout (the minimap, the advisors' faces) are flat stand-ins, over a plain
//! backdrop that stands for the city.
//!
//! `--watch <theme folder>` reads the theme from that folder and draws the scenes again whenever one of its files
//! changes (`.html`, `.css`, `.scss`, `theme.toml`, `mod.toml`, fonts, images); `--serve` also shows them on a local
//! page (`http://127.0.0.1:8791`, or the port the system picks for `--port 0`) that reloads by itself.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use avenue_ui::state::{BuildItem, ModSettingControl, ModSettingsEntry, RegionModButton, SettingChoice, Value};
use avenue_ui::{Rect, Size, ThemeSet, UiInput, UiLayer, UiSession, UiStateSnapshot};
use avenue_ui_blitz::BlitzBackend;

const USAGE: &str = "usage: blitz-preview \
                     [--scene god-new|mayor|tray-terraform|tray-daynight|vertical|region|region-mod-button|region-mega|\
                     options-display|options-audio|options-game|options-mods|options-mods-tint|options-mods-typing|all] \
                     [--width 1440] [--height 900] [--scale 1] [--out <dir>] [--theme <dir>] [--watch <theme dir>] \
                     [--serve] [--port 8791]";

/// The scenes `--scene all` draws, in this order.
const SCENES: &[&str] = &[
    "god-new",
    "mayor",
    "tray-terraform",
    "tray-daynight",
    "vertical",
    "region",
    "region-mod-button",
    "region-mega",
    "options-display",
    "options-audio",
    "options-game",
    "options-mods",
    "options-mods-tint",
    "options-mods-typing",
];

/// The keys clicked to open the options window from the city.
const OPEN_OPTIONS: [&str; 2] = [".k[data-key=options]", ".options-pop button:nth-child(3)"];

/// The widest and tallest picture drawn, in pixels (`--width` / `--height` times `--scale`): the backdrop is
/// allocated whole, so a larger side would ask for gigabytes.
const MAX_SIDE: u32 = 8192;

/// What the command line asks for.
#[derive(Debug)]
struct Options {
    scenes: Vec<&'static str>,
    width: u32,
    height: u32,
    scale: u32,
    out: Option<PathBuf>,
    theme: Option<PathBuf>,
    watch: bool,
    serve: Option<u16>,
}

fn parse_options(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        scenes: SCENES.to_vec(),
        width: 1440,
        height: 900,
        scale: 1,
        out: None,
        theme: None,
        watch: false,
        serve: None,
    };
    let mut port = 8791;
    let mut serve = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value\n{USAGE}"));
        let number = |text: String| text.parse::<u32>().ok().filter(|n| *n > 0).ok_or(format!("{text} is not a size"));
        match arg.as_str() {
            "--scene" => {
                let scene = value()?;
                options.scenes = if scene == "all" {
                    SCENES.to_vec()
                } else {
                    let known = SCENES.iter().find(|s| **s == scene).ok_or(format!("no scene {scene}\n{USAGE}"))?;
                    vec![*known]
                };
            }
            "--width" => options.width = number(value()?)?,
            "--height" => options.height = number(value()?)?,
            "--scale" => options.scale = number(value()?)?.min(4),
            "--out" => options.out = Some(PathBuf::from(value()?)),
            "--theme" => options.theme = Some(PathBuf::from(value()?)),
            "--watch" => {
                options.theme = Some(PathBuf::from(value()?));
                options.watch = true;
            }
            "--serve" => serve = true,
            "--port" => port = value()?.parse().map_err(|_| format!("not a port\n{USAGE}"))?,
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if serve {
        options.serve = Some(port);
    }
    for (name, side) in [("--width", options.width), ("--height", options.height)] {
        if side.checked_mul(options.scale).is_none_or(|pixels| pixels > MAX_SIDE) {
            return Err(format!("{name} {side} at scale {} is over {MAX_SIDE} pixels\n{USAGE}", options.scale));
        }
    }
    if options.out.is_none() && options.serve.is_none() {
        return Err(format!("nothing to do: give --out <dir>, --serve, or both\n{USAGE}"));
    }
    if options.serve.is_some() && !options.watch {
        return Err(format!("--serve shows a watched theme: give --watch <theme dir>\n{USAGE}"));
    }
    Ok(options)
}

// ---- Scenes --------------------------------------------------------------------------------------------------------

/// The Console's sample state: a city in full swing, and its region.
fn sample() -> UiStateSnapshot {
    serde_json::from_str(include_str!("../../tests/common/console.json")).expect("the sample state reads")
}

/// God mode before the city is founded, its Terraform menu grown to twelve tools so that its row scrolls.
fn unfounded() -> UiStateSnapshot {
    let mut state = sample();
    state.city.mode = "god".into();
    state.city.established = false;
    if let Some(group) = state.build_menu.iter_mut().find(|m| m.id == "terraform").and_then(|m| m.groups.first_mut())
        && let Some(item) = group.items.first().cloned()
    {
        let tools = ["Raise", "Lower", "Level", "Soften", "Plateau", "Mountain", "Valley", "Ridge", "Canyon", "Hill"];
        let more = tools.iter().map(|name| BuildItem {
            id: format!("preview-{}", name.to_lowercase()),
            label: (*name).into(),
            ..item.clone()
        });
        group.items.extend(more);
        group.items.truncate(12);
    }
    state
}

/// Five loaded mods as the options window's Mods tab lists them: Avenue's own with every kind of setting, one the
/// player trusts, one with nothing to set, and two more of Avenue's own.
fn sample_mods() -> Vec<ModSettingsEntry> {
    let control = |key: &str, label: &str, kind: &str, value: Value| ModSettingControl {
        key: key.into(),
        label: label.into(),
        kind: kind.into(),
        value,
        ..ModSettingControl::default()
    };
    let number = |key: &str, label: &str, kind: &str, value: Value, (min, max, step): (f64, f64, f64)| {
        ModSettingControl { min, max, step, ..control(key, label, kind, value) }
    };
    let choices = ["Off", "Daily", "Monthly"]
        .iter()
        .enumerate()
        .map(|(i, label)| SettingChoice { value: Value::from(i), label: (*label).into() })
        .collect();
    vec![
        ModSettingsEntry {
            id: "sample_a".into(),
            name: "Autosave".into(),
            summary: "Saves the open city every few game months, so a crash or a power cut never costs more than a \
                      few minutes of play. The copies it keeps are rotated, oldest first."
                .into(),
            version: "0.0.1".into(),
            author: "Avenue".into(),
            kind: "native".into(),
            monogram: "A".into(),
            badge: "official".into(),
            running: true,
            controls: vec![
                control("enabled", "Save on a timer", "bool", Value::Bool(true)),
                number("interval", "Minutes between saves", "int", Value::from(10), (1.0, 120.0, 1.0)),
                number("volume", "Chime volume", "float", Value::from(0.5), (0.0, 1.0, 0.1)),
                ModSettingControl { choices, ..control("backup", "Keep copies", "enum", Value::from(1)) },
                control("prefix", "File name prefix", "string", Value::from("auto")),
            ],
        },
        ModSettingsEntry {
            id: "traffic_tint".into(),
            name: "Traffic Tint".into(),
            summary: "Tints the busiest routes.".into(),
            version: "1.2.0".into(),
            author: "Ana Costa, Bo Lind".into(),
            kind: "wasm".into(),
            monogram: "TT".into(),
            badge: "curated".into(),
            running: true,
            controls: vec![
                ModSettingControl { pinned: true, ..control("overlay", "Route overlay", "bool", Value::Bool(false)) },
                control("labels", "Street labels", "bool", Value::Bool(true)),
                number("opacity", "Tint strength", "float", Value::from(0.75), (0.0, 1.0, 0.05)),
            ],
        },
        ModSettingsEntry {
            id: "sample_b".into(),
            name: "Visual Clarity".into(),
            summary: String::new(),
            version: "0.0.1".into(),
            author: String::new(),
            kind: "content".into(),
            monogram: "VC".into(),
            badge: "local".into(),
            running: false,
            controls: Vec::new(),
        },
        ModSettingsEntry {
            id: "sample_c".into(),
            name: "Giant City".into(),
            summary: "Joins a whole region into one mega city.".into(),
            version: "0.0.1".into(),
            author: "Avenue".into(),
            kind: "native".into(),
            monogram: "GC".into(),
            badge: "official".into(),
            running: true,
            controls: vec![control("backup", "Back the region up first", "bool", Value::Bool(true))],
        },
        ModSettingsEntry {
            id: "sample_d".into(),
            name: "Community Fixes".into(),
            summary: "Fixes long-standing bugs of the original game.".into(),
            version: "0.0.1".into(),
            author: "Avenue".into(),
            kind: "native".into(),
            monogram: "CF".into(),
            badge: "official".into(),
            running: true,
            controls: vec![control("ferries", "Ferries carry commuters", "bool", Value::Bool(false))],
        },
    ]
}

/// A moment of play: the state, the elements clicked to open what it shows and the text typed after.
struct Scene {
    state: UiStateSnapshot,
    clicks: Vec<&'static str>,
    typed: &'static str,
}

impl Scene {
    fn of(state: UiStateSnapshot) -> Scene {
        Scene { state, clicks: Vec::new(), typed: "" }
    }

    /// The options window open on `tab`, then the further `clicks`.
    fn options(tab: &'static str, clicks: &[&'static str]) -> Scene {
        let mut state = sample();
        state.mod_settings = sample_mods();
        let mut all = OPEN_OPTIONS.to_vec();
        all.push(tab);
        all.extend_from_slice(clicks);
        Scene { state, clicks: all, typed: "" }
    }
}

/// The scene `name`.
fn scene(name: &str) -> Scene {
    let region = |mod_button: bool, mega: bool| {
        let mut state = sample();
        state.scene = "region".into();
        if mod_button {
            state.region.region_mod_buttons = vec![RegionModButton {
                id: "mega".into(),
                owner: "giant_city".into(),
                label: "Mega City".into(),
                enabled: true,
            }];
        }
        state.region.is_large_city = mega;
        Scene::of(state)
    };
    match name {
        "god-new" => Scene::of(unfounded()),
        "tray-terraform" => Scene { clicks: vec![".key[data-key=terraform]"], ..Scene::of(unfounded()) },
        "tray-daynight" => Scene { clicks: vec![".key[data-key=daynight]"], ..Scene::of(unfounded()) },
        "vertical" => {
            let mut state = sample();
            state.hud_layout = "vertical".into();
            Scene::of(state)
        }
        "region" => region(false, false),
        // A running mod's button on the region strip (the way a mod such as Giant City reaches the player).
        "region-mod-button" => region(true, false),
        // A region that is one city as wide as the region: the badge by its name.
        "region-mega" => region(false, true),
        "options-display" => Scene::options(".win.options [data-tab=display]", &[]),
        "options-audio" => Scene::options(".win.options [data-tab=audio]", &[]),
        "options-game" => Scene::options(".win.options [data-tab=game]", &[]),
        "options-mods" => Scene::options(".win.options [data-tab=mods]", &[]),
        "options-mods-tint" => {
            Scene::options(".win.options [data-tab=mods]", &[".mod-list .mod-row[data-mod=traffic_tint]"])
        }
        // A quantity typed into the interval's box, not committed yet.
        "options-mods-typing" => Scene {
            typed: "45",
            ..Scene::options(
                ".win.options [data-tab=mods]",
                &[".mod-detail .field[data-setting='sample_a.interval'] .numbox"],
            )
        },
        _ => Scene::of(sample()),
    }
}

/// A session showing the scene `name` at the asked size, with its clicks and typing done.
fn session(name: &str, options: &Options) -> UiSession<BlitzBackend> {
    let Scene { state, clicks, typed } = scene(name);
    let scale = options.scale as f32;
    let size = Size { width: options.width * options.scale, height: options.height * options.scale };
    let mut session = UiSession::new(BlitzBackend::new(size, scale), themes(options), size, scale);
    session.set_state(&state);
    for click in clicks {
        if session.click(click).is_none() {
            eprintln!("blitz-preview: {name}: nothing matches {click}");
        }
    }
    for c in typed.chars() {
        session.input(&UiInput::Char(c));
    }
    session
}

// ---- Drawing -------------------------------------------------------------------------------------------------------

/// The theme: the folder given, or the theme the game builds in.
fn themes(options: &Options) -> ThemeSet {
    options.theme.as_deref().map_or_else(|| ThemeSet::builtin("default"), ThemeSet::load_dir)
}

/// One scene drawn at the asked size: the backdrop, flat stand-ins in the holes, then the HUD. RGBA, opaque.
fn render(name: &str, options: &Options) -> Vec<u8> {
    let scale = options.scale as f32;
    let size = Size { width: options.width * options.scale, height: options.height * options.scale };
    let mut session = session(name, options);
    // Long enough for the theme's transitions to come to rest.
    for _ in 0..30 {
        session.tick(1.0 / 30.0);
    }
    for error in session.errors() {
        eprintln!("blitz-preview: {name}: {error:?}");
    }
    let mut hud = UiLayer::default();
    session.paint(&mut hud);
    let mut rgba = backdrop(size.width, size.height);
    for region in session.view_regions() {
        let colour = if region.name == "minimap" {
            [44, 74, 48]
        } else if region.name.starts_with("advisor-face:") {
            [138, 135, 128]
        } else {
            continue;
        };
        fill(&mut rgba, size.width, scaled(region.rect, scale), colour);
    }
    over(&mut rgba, &hud);
    rgba
}

/// A plain stand-in for the city: a soft green-to-brown ground with a faint grid, so see-through parts show.
fn backdrop(width: u32, height: u32) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let t = y as f32 / height.max(1) as f32;
        let base = [72.0 + 40.0 * t, 104.0 - 10.0 * t, 70.0 - 6.0 * t];
        for x in 0..width {
            let line = if x % 64 == 0 || y % 64 == 0 { 14.0 } else { 0.0 };
            rgba.extend(base.map(|c| (c + line).clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    rgba
}

/// A logical rectangle in physical pixels: `x, y, width, height`.
fn scaled(rect: Rect, scale: f32) -> [u32; 4] {
    let at = |v: f32| (v * scale).round().max(0.0) as u32;
    [at(rect.x), at(rect.y), at(rect.width), at(rect.height)]
}

fn fill(rgba: &mut [u8], width: u32, [x0, y0, w, h]: [u32; 4], colour: [u8; 3]) {
    let height = rgba.len() as u32 / 4 / width.max(1);
    for y in y0..(y0 + h).min(height) {
        for x in x0..(x0 + w).min(width) {
            let at = (y as usize * width as usize + x as usize) * 4;
            rgba[at..at + 3].copy_from_slice(&colour);
        }
    }
}

/// Lays the premultiplied HUD over the opaque picture of the same size.
fn over(under: &mut [u8], top: &UiLayer) {
    for (to, from) in under.chunks_exact_mut(4).zip(top.pixels.chunks_exact(4)) {
        let keep = 255 - u32::from(from[3]);
        for c in 0..3 {
            to[c] = (u32::from(from[c]) + u32::from(to[c]) * keep / 255).min(255) as u8;
        }
    }
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut w| w.write_image_data(rgba)).map_err(|e| format!("png: {e}"))?;
    Ok(bytes)
}

/// Draws every asked scene, writes them to `--out` and returns them as PNG files by scene name.
fn draw_all(options: &Options) -> Result<BTreeMap<&'static str, Vec<u8>>, String> {
    if let Some(out) = &options.out {
        std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    let mut shots = BTreeMap::new();
    for name in &options.scenes {
        let rgba = render(name, options);
        let png = encode_png(options.width * options.scale, options.height * options.scale, &rgba)?;
        if let Some(out) = &options.out {
            let path = out.join(format!("{name}.png"));
            std::fs::write(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?;
            eprintln!("blitz-preview: {}", path.display());
        }
        shots.insert(*name, png);
    }
    Ok(shots)
}

// ---- Watching and serving ------------------------------------------------------------------------------------------

/// The newest change time of the files under `dir`, and how many there are (a deleted file counts as a change
/// too). Every file the theme loader may read counts: markup, CSS and SCSS, the `theme.toml` / `mod.toml`
/// manifests, fonts and images. Hidden files (editor swap files) are left out. A link to a file counts with its
/// target's time; a link to a folder is never followed, so a link back up the tree cannot loop.
fn theme_stamp(dir: &Path) -> (Option<SystemTime>, usize) {
    let mut newest = None;
    let mut files = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            // Follows a link to its target for the time; a link to a folder is skipped.
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if meta.is_file() {
                files += 1;
                newest = newest.max(meta.modified().ok());
            }
        }
    }
    (newest, files)
}

/// What the local page shows: the latest PNG of every scene, and a number that grows with every new drawing.
#[derive(Default)]
struct Shots {
    version: u64,
    pngs: BTreeMap<&'static str, Vec<u8>>,
}

/// The page: every scene, reloaded when the version moves on.
fn page(shots: &Shots) -> String {
    let images: String = shots
        .pngs
        .keys()
        .map(|name| {
            format!("<figure><figcaption>{name}</figcaption><img src=\"/{name}.png?v={}\"></figure>", shots.version)
        })
        .collect();
    format!(
        "<!doctype html><meta charset=utf-8><title>Avenue UI preview</title>\
         <style>body{{margin:0;background:#111;color:#ccc;font:13px sans-serif}}figure{{margin:12px}}\
         img{{max-width:100%;display:block;border:1px solid #333}}</style>{images}\
         <script>let v={};setInterval(async()=>{{try{{const r=await fetch('/version');\
         if(+(await r.text())!==v)location.reload()}}catch(e){{}}}},500)</script>",
        shots.version
    )
}

/// The longest request line read, in bytes: the page asks only for short paths.
const MAX_REQUEST_LINE: u64 = 8 * 1024;

/// How long a connection may stay silent before the server gives up on it.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

fn answer(mut stream: TcpStream, shots: &Mutex<Shots>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let mut line = Vec::new();
    BufReader::new((&stream).take(MAX_REQUEST_LINE)).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") && line.len() as u64 >= MAX_REQUEST_LINE {
        let head = "HTTP/1.1 414 URI Too Long\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        return stream.write_all(head.as_bytes());
    }
    let line = String::from_utf8_lossy(&line);
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split('?').next().unwrap_or("/");
    let shots = shots.lock().map_err(|_| std::io::Error::other("the shots are poisoned"))?;
    let (status, kind, body) = if path == "/" {
        ("200 OK", "text/html; charset=utf-8", page(&shots).into_bytes())
    } else if path == "/version" {
        ("200 OK", "text/plain", shots.version.to_string().into_bytes())
    } else if let Some(png) =
        path.strip_prefix('/').and_then(|p| p.strip_suffix(".png")).and_then(|n| shots.pngs.get(n))
    {
        ("200 OK", "image/png", png.clone())
    } else {
        ("404 Not Found", "text/plain", b"not found".to_vec())
    };
    drop(shots);
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)
}

/// Serves the page on the loopback address only, from a thread of its own; each connection is answered on a short
/// thread of its own, so a silent one (a browser's preconnect) never holds up the others. Returns the address bound,
/// whose port is the system's pick for `--port 0`.
fn serve(port: u16, shots: Arc<Mutex<Shots>>) -> Result<std::net::SocketAddr, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
    eprintln!("blitz-preview: http://{addr}");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let shots = Arc::clone(&shots);
            std::thread::spawn(move || {
                if let Err(e) = answer(stream, &shots) {
                    eprintln!("blitz-preview: {e}");
                }
            });
        }
    });
    Ok(addr)
}

fn run(options: &Options) -> Result<(), String> {
    let shots = Arc::new(Mutex::new(Shots::default()));
    let publish = |pngs| {
        if let Ok(mut shots) = shots.lock() {
            shots.version += 1;
            shots.pngs = pngs;
        }
    };
    publish(draw_all(options)?);
    if !options.watch {
        return Ok(());
    }
    if let Some(port) = options.serve {
        serve(port, Arc::clone(&shots))?;
    }
    let dir = options.theme.clone().unwrap_or_default();
    eprintln!("blitz-preview: watching {} (Ctrl+C to stop)", dir.display());
    let mut stamp = theme_stamp(&dir);
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = theme_stamp(&dir);
        if now == stamp {
            continue;
        }
        stamp = now;
        match draw_all(options) {
            Ok(pngs) => publish(pngs),
            Err(e) => eprintln!("blitz-preview: {e}"),
        }
    }
}

fn main() -> std::process::ExitCode {
    match parse_options(std::env::args().skip(1)).and_then(|options| run(&options)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scenes that show the options window, one per tab and state: the window must stand in the same place in
    /// all.
    const OPTIONS_SCENES: &[&str] = &[
        "options-display",
        "options-audio",
        "options-game",
        "options-mods",
        "options-mods-tint",
        "options-mods-typing",
    ];

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_command_line_reads() {
        let options = parse_options(args("--scene mayor --width 800 --height 600 --out shots")).expect("it reads");
        assert_eq!((options.scenes, options.width, options.height), (vec!["mayor"], 800, 600));
        assert_eq!(options.out, Some(PathBuf::from("shots")));
        let all = parse_options(args("--scene all --out x")).expect("it reads");
        assert_eq!(all.scenes, SCENES);
        let watched = parse_options(args("--watch theme --serve")).expect("it reads");
        assert_eq!((watched.watch, watched.serve), (true, Some(8791)));
        assert!(parse_options(args("--scene nope --out x")).is_err());
        assert!(parse_options(args("--scene mayor")).is_err(), "nothing to do");
        assert!(parse_options(args("--serve")).is_err(), "nothing to watch");
    }

    /// Every scene draws without a theme error, at the asked size, with the HUD over the backdrop; every element it
    /// clicks is there.
    #[test]
    fn every_scene_draws() {
        let options = parse_options(args("--width 960 --height 600 --out unused")).expect("it reads");
        for name in SCENES {
            let Scene { state, clicks, .. } = scene(name);
            let size = Size { width: 960, height: 600 };
            let mut session = UiSession::new(BlitzBackend::new(size, 1.0), themes(&options), size, 1.0);
            session.set_state(&state);
            for click in clicks {
                assert!(session.click(click).is_some(), "{name}: {click}");
            }
            assert_eq!(session.errors(), Vec::new(), "{name}");
            let rgba = render(name, &options);
            assert_eq!(rgba.len(), 960 * 600 * 4, "{name}");
            assert!(rgba.chunks_exact(4).all(|p| p[3] == 255), "{name}: opaque");
            assert!(USAGE.contains(name), "{name} is in the usage line");
        }
        let god = scene("god-new").state;
        assert!(god.city.mode == "god" && !god.city.established);
        assert_eq!(scene("tray-terraform").clicks, [".key[data-key=terraform]"]);
        let button = scene("region-mod-button").state;
        assert!(button.region.region_mod_buttons.len() == 1 && !button.region.is_large_city);
        let mega = scene("region-mega").state;
        assert!(mega.region.region_mod_buttons.is_empty() && mega.region.is_large_city);
        assert_eq!(scene("options-mods").state.mod_settings.len(), 5);
        assert!(OPTIONS_SCENES.iter().all(|name| SCENES.contains(name)));
    }

    /// The options window stands in one place, at one size, in every options scene: whichever tab is shown, whichever
    /// mod is chosen, while a quantity is typed.
    #[test]
    fn the_options_window_stands_still_in_every_options_scene() {
        let options = parse_options(args("--width 1440 --height 900 --out unused")).expect("it reads");
        let place = |name: &str| {
            let mut session = session(name, &options);
            assert_eq!(session.errors(), Vec::new(), "{name}");
            [".win.options", ".win.options .win-head .tabs"]
                .map(|selector| session.query(selector).first().unwrap_or_else(|| panic!("{name}: no {selector}")).rect)
        };
        let first = place(OPTIONS_SCENES[0]);
        for name in &OPTIONS_SCENES[1..] {
            assert_eq!(place(name), first, "{name}");
        }
        let mut typing = session("options-mods-typing", &options);
        let field = ".mod-detail .field[data-setting='sample_a.interval'] .numbox";
        assert_eq!(typing.query(&format!("{field}.on")).len(), 1, "the box has the keyboard");
        assert_eq!(typing.query(field)[0].text.trim(), "45");
        let mut tint = session("options-mods-tint", &options);
        assert_eq!(tint.query(".mod-list .mod-row.on[data-mod=traffic_tint]").len(), 1);
    }

    /// With the options window up the notes are hidden, so the shot draws no stand-in face where they were.
    #[test]
    fn an_open_window_leaves_no_face_stand_ins() {
        let options = parse_options(args("--width 1440 --height 900 --out unused")).expect("it reads");
        let mut session = session("options-mods", &options);
        for _ in 0..30 {
            session.tick(1.0 / 30.0);
        }
        session.paint(&mut UiLayer::default());
        let faces: Vec<_> =
            session.view_regions().into_iter().filter(|region| region.name.starts_with("advisor-face:")).collect();
        assert!(faces.is_empty(), "{faces:?}");
    }

    /// `--watch` redraws on every file the theme loader reads: `.scss` (compiled), `theme.toml` and `mod.toml` (the
    /// manifests), not only `.html` and `.css`.
    #[test]
    fn theme_stamp_sees_scss_and_manifest_edits() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let scss = dir.path().join("theme.scss");
        std::fs::write(&scss, "a { color: red; }").expect("write");
        let before = theme_stamp(dir.path());
        let later = SystemTime::now() + Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&scss).and_then(|f| f.set_modified(later)).expect("touch");
        let edited = theme_stamp(dir.path());
        assert_ne!(before, edited, "an edited .scss is a change");
        std::fs::write(dir.path().join("theme.toml"), "name = \"x\"").expect("write");
        let with_manifest = theme_stamp(dir.path());
        assert_ne!(edited, with_manifest, "a new theme.toml is a change");
        std::fs::write(dir.path().join("mod.toml"), "id = \"x\"").expect("write");
        assert_ne!(with_manifest, theme_stamp(dir.path()), "a new mod.toml is a change");
    }

    /// Two links back to the theme folder must not send the watcher round in circles: the walk ends at once and
    /// still sees the real files.
    #[cfg(unix)]
    #[test]
    fn a_symlink_loop_does_not_hang_the_watcher() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("theme.css"), "a{}").expect("write");
        std::os::unix::fs::symlink(".", dir.path().join("a")).expect("link");
        std::os::unix::fs::symlink(".", dir.path().join("b")).expect("link");
        let path = dir.path().to_path_buf();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(theme_stamp(&path));
        });
        let (_, files) = receiver.recv_timeout(Duration::from_secs(2)).expect("the walk ends within two seconds");
        assert_eq!(files, 1, "the real file once, nothing through the links");
    }

    fn get(addr: std::net::SocketAddr, path: &str) -> std::io::Result<String> {
        let mut client = TcpStream::connect(addr)?;
        client.set_read_timeout(Some(Duration::from_secs(3)))?;
        client.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())?;
        let mut reply = String::new();
        std::io::Read::read_to_string(&mut client, &mut reply)?;
        Ok(reply)
    }

    fn served() -> std::net::SocketAddr {
        let shots = Arc::new(Mutex::new(Shots { version: 3, pngs: BTreeMap::new() }));
        serve(0, shots).expect("it binds")
    }

    /// `--port 0` asks the system for a free port: the server reports the one it got, never `:0`.
    #[test]
    fn port_zero_reports_the_bound_port() {
        let addr = served();
        assert_ne!(addr.port(), 0);
        assert!(addr.ip().is_loopback());
        assert!(get(addr, "/version").expect("it answers").ends_with("\r\n\r\n3"));
    }

    /// A browser's preconnect (a socket that sends nothing) must not stall the page's `/version` poll.
    #[test]
    fn an_idle_connection_does_not_block_the_page() {
        let addr = served();
        let _idle = TcpStream::connect(addr).expect("connect");
        let started = std::time::Instant::now();
        let reply = get(addr, "/version").expect("the second client is answered");
        assert!(reply.starts_with("HTTP/1.1 200 OK"), "{reply}");
        assert!(started.elapsed() < Duration::from_secs(1), "answered in {:?}", started.elapsed());
    }

    /// A request line without an end is read only up to a cap: the connection is closed (or refused with 414) and
    /// the next request is served.
    #[test]
    fn an_overlong_request_line_is_cut_off() {
        let addr = served();
        let mut client = TcpStream::connect(addr).expect("connect");
        client.set_read_timeout(Some(Duration::from_secs(3))).expect("timeout");
        let _ = client.write_all(&vec![b'A'; 64 * 1024]);
        let mut reply = Vec::new();
        match std::io::Read::read_to_end(&mut client, &mut reply) {
            Ok(_) => assert!(reply.is_empty() || reply.starts_with(b"HTTP/1.1 414"), "{reply:?}"),
            Err(e) => assert!(
                !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
                "the server waited for the rest of the line: {e}"
            ),
        }
        assert!(get(addr, "/version").expect("still serving").starts_with("HTTP/1.1 200 OK"));
    }

    /// Sizes are capped so the backdrop never asks for gigabytes and `width * scale` never overflows.
    #[test]
    fn huge_sizes_are_refused() {
        assert!(parse_options(args("--width 100000 --height 100000 --out x")).is_err());
        assert!(parse_options(args("--width 2000000000 --scale 4 --out x")).is_err());
        assert!(parse_options(args("--width 4000 --scale 4 --out x")).is_err(), "16000 pixels wide");
        let ok = parse_options(args("--width 2000 --height 1000 --scale 4 --out x")).expect("8000x4000 is fine");
        assert_eq!((ok.width, ok.height, ok.scale), (2000, 1000, 4));
        assert_eq!(parse_options(args("--scale 9 --out x")).expect("it reads").scale, 4, "the scale is capped");
        assert!(parse_options(args("--width 0 --out x")).is_err());
        assert!(parse_options(args("--width -5 --out x")).is_err());
        assert!(parse_options(args("--width")).is_err(), "a missing value");
        assert_eq!(parse_options(args("--watch t --serve --port 0")).expect("it reads").serve, Some(0));
        assert!(parse_options(args("--watch t --serve --port 70000")).is_err());
    }

    #[test]
    fn the_page_lists_every_scene() {
        let shots = Shots { version: 7, pngs: [("mayor", vec![1]), ("region", vec![2])].into_iter().collect() };
        let html = page(&shots);
        assert!(html.contains("/mayor.png?v=7") && html.contains("/region.png?v=7") && html.contains("let v=7;"));
    }
}
