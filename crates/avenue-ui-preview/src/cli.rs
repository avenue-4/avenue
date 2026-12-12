//! The command line of `ui-preview` and `avenue ui preview`.
//!
//! Two modes:
//!
//! - **Server** (the default): the inspector on `http://127.0.0.1:8791` (or the `--port`/`--host` asked; port 0 lets
//!   the system pick and prints the real one). A theme folder is watched and read again on every edit.
//! - **Batch** (`--out <dir>` or `--shot <file>`): every asked scene drawn to a PNG, plus `report.json` with what
//!   each scene found. Exit code 3 when a theme problem or a scene click that matched nothing turned up (the CI gate),
//!   unless `--allow-errors`.
//!
//! Exit codes: 0 done, 1 an I/O or start-up failure, 2 a usage mistake, 3 batch problems.

use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use avenue_ui::ThemeSet;
use serde_json::{Value, json};

use crate::api::{
    ApiAction, ChangeSource, Command, DEFAULT_SCENE, EngineApi, EngineConfig, Locale, MAX_SCALE, Reply, ThemeSource,
};
use crate::engine::{Engine, check_size};
use crate::mods::ModCatalog;
use crate::scenes::{self, SCENES};
use crate::server::{DEFAULT_PORT, Server, ServerConfig, exposure_warning};
use crate::watcher::Watcher;

/// The usage text (`--help`).
pub const USAGE: &str = "\
usage: avenue ui preview [options]        (also: ui-preview [options])

Draws Avenue's HTML HUD without the game: no game data, no window, no GPU.

Theme:
  --theme <dir|id>     a theme folder (watched for edits) or a built-in theme id (default: default; console = default)
  --mod <dir>          a mod folder (mod.toml): its theme is found the way the game finds it; exclusive with --theme
  --watch <dir>        the same as --theme <dir> (older spelling)
  --no-watch           do not watch the theme folder

Server (the default):
  --port <n>           0..65535 (default 8791; 0 picks a free port and prints it)
  --host <ip>          the address to listen on (default 127.0.0.1)
  --open               open the inspector in the browser
  --json               print one JSON line {url, port, pid} for scripts
  --serve              serve also when --out is given (draws the shots first)

Batch:
  --out <dir>          draw the scenes to <dir>/<scene>.png plus <dir>/report.json
  --shot <file.png>    draw one scene to one PNG
  --scene <name|all>   the scene (default mayor; all = every scene, batch only)
  --allow-errors       exit 0 even when a theme problem or an unmatched click turned up

Picture:
  --width <px> --height <px>   logical size (default 1440 x 900; each side times the scale at most 8192)
  --scale <1..4>       physical pixels per logical pixel (default 1; larger values are capped at 4)
  --lang <tag|all>     en, pt-BR, es, de, ru, zh-CN (all: every language, batch only)
  --night              night over the city
  --simulate           the city runs by itself while the speed is above 0

Exit codes: 0 done, 1 I/O or start-up failure, 2 usage mistake, 3 batch problems.";

/// What the command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    pub theme: ThemeSource,
    pub watch: bool,
    pub host: IpAddr,
    pub port: u16,
    pub open: bool,
    pub json: bool,
    /// Serve even with `--out`.
    pub serve: bool,
    /// The scenes asked for, by their canonical names; `None` for `all`.
    pub scene: Option<String>,
    pub shot: Option<PathBuf>,
    pub out: Option<PathBuf>,
    pub allow_errors: bool,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    /// The languages; more than one only for `--lang all`.
    pub langs: Vec<Locale>,
    pub night: bool,
    pub simulate: bool,
    /// Warnings found while reading (a capped scale, a public address).
    pub warnings: Vec<String>,
}

impl Default for Args {
    fn default() -> Args {
        Args {
            theme: ThemeSource::Builtin(avenue_ui::DEFAULT_THEME.to_owned()),
            watch: true,
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: DEFAULT_PORT,
            open: false,
            json: false,
            serve: false,
            scene: Some(DEFAULT_SCENE.to_owned()),
            shot: None,
            out: None,
            allow_errors: false,
            width: 1440,
            height: 900,
            scale: 1,
            langs: vec![Locale::En],
            night: false,
            simulate: false,
            warnings: Vec::new(),
        }
    }
}

impl Args {
    /// Batch mode: pictures are asked for.
    #[must_use]
    pub fn batch(&self) -> bool {
        self.out.is_some() || self.shot.is_some()
    }

    /// Server mode: no pictures are asked for, or serving is asked for as well.
    #[must_use]
    pub fn server(&self) -> bool {
        !self.batch() || self.serve
    }
}

/// What the command line reads as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    Help,
    Run(Box<Args>),
}

/// The theme a `--theme` value names: an existing folder, else a built-in id.
fn theme_arg(value: &str) -> Result<ThemeSource, String> {
    let path = Path::new(value);
    if path.is_dir() {
        return Ok(ThemeSource::Dir(path.to_path_buf()));
    }
    if ThemeSet::is_builtin(value) {
        return Ok(ThemeSource::Builtin(value.to_owned()));
    }
    let known: Vec<&str> = ThemeSet::builtin_themes().into_iter().map(|(id, _)| id).collect();
    Err(format!(
        "--theme {value}: neither a folder nor a built-in theme (built-in: {}, {})",
        known.join(", "),
        avenue_ui::CONSOLE_ALIAS
    ))
}

fn tags() -> String {
    Locale::ALL.iter().map(|l| l.tag()).collect::<Vec<_>>().join(", ")
}

/// Reads the arguments (after `preview`, or after the program's name for `ui-preview`).
///
/// # Errors
/// A usage mistake, with what is wrong.
pub fn parse(args: &[String]) -> Result<Parsed, String> {
    let mut parsed = Args::default();
    let mut theme_given = false;
    let mut mod_given = false;
    let mut lang_all = false;
    let mut scale_asked = 1;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = || iter.next().cloned().ok_or_else(|| format!("{arg} needs a value"));
        let size = |text: String, name: &str| {
            text.trim().parse::<u32>().ok().filter(|n| *n > 0).ok_or(format!("{name} {text}: not a size above 0"))
        };
        match arg.as_str() {
            "--help" | "-h" => return Ok(Parsed::Help),
            "--theme" | "--watch" => {
                parsed.theme = theme_arg(&value()?)?;
                theme_given = true;
            }
            "--mod" => {
                let dir = PathBuf::from(value()?);
                if !dir.join("mod.toml").is_file() {
                    return Err(format!("--mod {}: no mod.toml in that folder", dir.display()));
                }
                parsed.theme = ThemeSource::Mod(dir);
                mod_given = true;
            }
            "--no-watch" => parsed.watch = false,
            "--port" => {
                let text = value()?;
                parsed.port = text.trim().parse().map_err(|_| format!("--port {text}: not a port (0 to 65535)"))?;
            }
            "--host" => {
                let text = value()?;
                parsed.host = text.trim().parse().map_err(|_| format!("--host {text}: not an IP address"))?;
            }
            "--open" => parsed.open = true,
            "--json" => parsed.json = true,
            "--serve" => parsed.serve = true,
            "--scene" => {
                let name = value()?;
                parsed.scene = if name == "all" {
                    None
                } else {
                    let scene = scenes::find(&name).ok_or_else(|| {
                        format!("--scene {name}: no such scene; the scenes: all, {}", scenes::names())
                    })?;
                    Some(scene.name.to_owned())
                };
            }
            "--shot" => parsed.shot = Some(PathBuf::from(value()?)),
            "--out" => parsed.out = Some(PathBuf::from(value()?)),
            "--allow-errors" => parsed.allow_errors = true,
            "--width" => parsed.width = size(value()?, "--width")?,
            "--height" => parsed.height = size(value()?, "--height")?,
            "--scale" => scale_asked = size(value()?, "--scale")?,
            "--lang" => {
                let tag = value()?;
                if tag == "all" {
                    lang_all = true;
                    parsed.langs = Locale::ALL.to_vec();
                } else {
                    let locale =
                        Locale::parse(&tag).ok_or_else(|| format!("--lang {tag}: one of {}, or all", tags()))?;
                    parsed.langs = vec![locale];
                }
            }
            "--night" => parsed.night = true,
            "--simulate" => parsed.simulate = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if theme_given && mod_given {
        return Err("--theme and --mod cannot be given together".to_owned());
    }
    if scale_asked > MAX_SCALE {
        parsed.warnings.push(format!("--scale {scale_asked} is capped at {MAX_SCALE}"));
    }
    parsed.scale = scale_asked.min(MAX_SCALE);
    check_size(parsed.width, parsed.height, parsed.scale).map_err(|e| format!("{e} (--width/--height/--scale)"))?;
    if let Some(shot) = &parsed.shot {
        if parsed.scene.is_none() {
            return Err("--shot draws one scene: give --scene <name>, not all".to_owned());
        }
        if parsed.out.is_some() {
            return Err("--shot and --out cannot be given together".to_owned());
        }
        if lang_all {
            return Err("--shot draws one language: give --lang <tag>, not all".to_owned());
        }
        let parent = shot.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if !parent.is_dir() {
            return Err(format!("--shot {}: the folder {} does not exist", shot.display(), parent.display()));
        }
    }
    if !parsed.batch() {
        if parsed.scene.is_none() {
            return Err("--scene all draws pictures: give --out <dir>".to_owned());
        }
        if lang_all {
            return Err("--lang all draws pictures: give --out <dir>".to_owned());
        }
    }
    if parsed.server() {
        parsed.warnings.extend(exposure_warning(parsed.host, parsed.port));
    }
    Ok(Parsed::Run(Box::new(parsed)))
}

/// The folders watched for a theme source, when watching is on: a built-in theme is part of the binary.
fn watch_roots(args: &Args) -> Option<Vec<PathBuf>> {
    match &args.theme {
        _ if !args.watch => None,
        ThemeSource::Builtin(_) => None,
        ThemeSource::Dir(dir) | ThemeSource::Mod(dir) => Some(vec![dir.clone()]),
    }
}

fn engine_config(args: &Args, mods: Option<Box<dyn ModCatalog + Send>>, watcher: bool) -> EngineConfig {
    let watcher = if watcher {
        watch_roots(args).map(|roots| Box::new(Watcher::new(roots)) as Box<dyn ChangeSource>)
    } else {
        None
    };
    EngineConfig {
        theme: args.theme.clone(),
        width: args.width,
        height: args.height,
        scale: args.scale,
        scene: args.scene.clone().unwrap_or_else(|| DEFAULT_SCENE.to_owned()),
        locale: args.langs.first().copied().unwrap_or_default(),
        night: args.night,
        simulate: args.simulate,
        mods,
        watcher,
    }
}

/// Runs `avenue ui preview` with the arguments after `preview`; `mods` lists the mods of the Mods tab (the game binary
/// passes the real ones; `None` gives the sample mods). Returns the exit code.
#[must_use]
pub fn run_subcommand(args: &[String], mods: Option<Box<dyn ModCatalog + Send>>) -> i32 {
    match parse(args) {
        Ok(Parsed::Help) => {
            println!("{USAGE}");
            0
        }
        Ok(Parsed::Run(args)) => run(&args, mods),
        Err(message) => {
            eprintln!("ui-preview: {message}\n\n{USAGE}");
            2
        }
    }
}

/// Runs the preview with the process's arguments (the program name first) and returns the exit code.
#[must_use]
pub fn main_legacy(args: impl IntoIterator<Item = String>) -> i32 {
    let args: Vec<String> = args.into_iter().skip(1).collect();
    run_subcommand(&args, None)
}

fn run(args: &Args, mods: Option<Box<dyn ModCatalog + Send>>) -> i32 {
    for warning in &args.warnings {
        eprintln!("ui-preview: {warning}");
    }
    if !args.server() {
        return batch(args, mods);
    }
    let mut mods = mods;
    if args.batch() {
        // Pictures first, with the sample mods: the server keeps the real ones.
        let code = batch(args, None);
        if code == 1 {
            return code;
        }
    }
    serve(args, mods.take())
}

/// Draws the asked scenes in the asked languages; writes the PNGs and the report. The exit code.
fn batch(args: &Args, mods: Option<Box<dyn ModCatalog + Send>>) -> i32 {
    let mut engine = match Engine::new(engine_config(args, mods, false)) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("ui-preview: {e}");
            return 1;
        }
    };
    let names: Vec<&str> = match &args.scene {
        Some(name) => vec![name.as_str()],
        None => SCENES.iter().map(|scene| scene.name).collect(),
    };
    let several_langs = args.langs.len() > 1;
    let mut entries = Vec::new();
    let mut problems = 0;
    for locale in &args.langs {
        if let Reply::Error(e) = engine.handle(Command::Action(ApiAction::Lang { value: *locale })) {
            eprintln!("ui-preview: {}", e.error);
            return 1;
        }
        for name in &names {
            if let Err(e) = engine.select_scene(name) {
                eprintln!("ui-preview: {e}");
                return 1;
            }
            engine.settle();
            let frame = engine.frame();
            let png = match crate::frame::encode_png(frame.width, frame.height, &frame.rgba, false) {
                Ok(png) => png,
                Err(e) => {
                    eprintln!("ui-preview: {e}");
                    return 1;
                }
            };
            let (path, relative) = match (&args.shot, &args.out) {
                (Some(shot), _) => (shot.clone(), shot.display().to_string()),
                (None, Some(out)) => {
                    let relative =
                        if several_langs { format!("{}/{name}.png", locale.tag()) } else { format!("{name}.png") };
                    (out.join(&relative), relative)
                }
                (None, None) => unreachable!("batch mode has --shot or --out"),
            };
            if let Err(e) =
                path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, png))
            {
                eprintln!("ui-preview: {}: {e}", path.display());
                return 1;
            }
            let report = engine.scene_report();
            for error in &report.errors {
                eprintln!("ui-preview: {name}: {}/{}:{}: {}", error.source, error.file, error.line, error.message);
            }
            for selector in &report.unmatched {
                eprintln!("ui-preview: {name}: nothing matches {selector}");
            }
            problems += report.errors.len() + report.unmatched.len();
            let mut entry = serde_json::to_value(&report).unwrap_or(Value::Null);
            if let Value::Object(map) = &mut entry {
                map.insert("png".to_owned(), Value::String(relative));
                map.insert("locale".to_owned(), Value::String(locale.tag().to_owned()));
            }
            entries.push(entry);
            eprintln!("ui-preview: {}", path.display());
        }
    }
    if let Some(out) = &args.out {
        let state = match engine.handle(Command::State) {
            Reply::State(view) => view,
            _ => {
                eprintln!("ui-preview: the engine gave no state");
                return 1;
            }
        };
        let report = json!({ "theme": state.theme, "size": state.size, "scenes": entries });
        let path = out.join("report.json");
        let text = serde_json::to_string_pretty(&report).unwrap_or_default();
        if let Err(e) = std::fs::write(&path, text) {
            eprintln!("ui-preview: {}: {e}", path.display());
            return 1;
        }
    }
    if problems > 0 && !args.allow_errors {
        eprintln!("ui-preview: {problems} problem(s) found (--allow-errors to accept them)");
        return 3;
    }
    0
}

/// Serves the inspector until the process is stopped.
fn serve(args: &Args, mods: Option<Box<dyn ModCatalog + Send>>) -> i32 {
    let config = ServerConfig { host: args.host, port: args.port, ..ServerConfig::default() };
    let engine = engine_config(args, mods, true);
    let server = match Server::start(config, move || Engine::new(engine)) {
        Ok(server) => server,
        Err(e) => {
            eprintln!("ui-preview: {e}");
            return 1;
        }
    };
    let url = server.url();
    let mut stdout = std::io::stdout();
    let line = if args.json {
        json!({ "url": url, "port": server.addr().port(), "pid": std::process::id() }).to_string()
    } else {
        format!("ui-preview: serving {url} (Ctrl+C to stop)")
    };
    if writeln!(stdout, "{line}").and_then(|()| stdout.flush()).is_err() {
        return 1;
    }
    if args.open {
        open_browser(&url);
    }
    server.wait();
    0
}

/// Opens our own inspector's address in the system's browser.
fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let opened = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let opened = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = opened {
        eprintln!("ui-preview: could not open a browser ({e}); open {url} by hand");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn run_args(line: &str) -> Args {
        match parse(&args(line)) {
            Ok(Parsed::Run(args)) => *args,
            other => panic!("{line}: {other:?}"),
        }
    }

    fn refused(line: &str) -> String {
        parse(&args(line)).expect_err(line)
    }

    /// Every flag is read into its field.
    #[test]
    fn parses_every_flag() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().display();
        let read = run_args(&format!(
            "--theme {theme} --no-watch --port 0 --host 127.0.0.1 --open --json --serve --scene region-restore \
             --out {theme}/shots --allow-errors --width 1280 --height 720 --scale 2 --lang pt-BR --night --simulate"
        ));
        assert_eq!(read.theme, ThemeSource::Dir(dir.path().to_path_buf()));
        assert!(
            !read.watch && read.open && read.json && read.serve && read.allow_errors && read.night && read.simulate
        );
        assert_eq!(read.port, 0);
        assert_eq!(read.scene.as_deref(), Some("restore-list"), "an alias reads as the scene's name");
        assert_eq!((read.width, read.height, read.scale), (1280, 720, 2));
        assert_eq!(read.langs, [Locale::PtBr]);
        assert!(read.batch() && read.server());
        let defaults = run_args("");
        assert_eq!(defaults.theme, ThemeSource::Builtin("default".into()));
        assert_eq!((defaults.port, defaults.width, defaults.height, defaults.scale), (DEFAULT_PORT, 1440, 900, 1));
        assert!(defaults.server() && !defaults.batch() && defaults.warnings.is_empty());
        assert_eq!(run_args("--theme console").theme, ThemeSource::Builtin("console".into()));
    }

    /// A theme folder and a mod folder are two different sources: one at a time.
    #[test]
    fn theme_and_mod_are_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mod.toml"), "id = \"m\"\n").unwrap();
        let path = dir.path().display();
        assert_eq!(run_args(&format!("--mod {path}")).theme, ThemeSource::Mod(dir.path().to_path_buf()));
        assert!(refused(&format!("--theme default --mod {path}")).contains("together"));
        let empty = tempfile::tempdir().unwrap();
        assert!(refused(&format!("--mod {}", empty.path().display())).contains("mod.toml"));
        assert!(refused("--theme no-such-theme").contains("default"), "lists the built-in themes");
    }

    /// `--shot` draws one scene into an existing folder.
    #[test]
    fn shot_takes_one_scene() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("m.png");
        assert!(refused(&format!("--scene all --shot {}", shot.display())).contains("one scene"));
        assert!(refused(&format!("--shot {}/missing/m.png", dir.path().display())).contains("does not exist"));
        assert!(run_args(&format!("--shot {}", shot.display())).batch());
        assert!(refused("--scene all").contains("--out"), "all is for batch mode");
        assert!(refused("--scene nowhere").contains("god-new"), "lists the scenes");
    }

    /// The six languages, or all of them in batch mode.
    #[test]
    fn unknown_lang_lists_the_six() {
        let message = refused("--lang fr");
        for tag in ["en", "pt-BR", "es", "de", "ru", "zh-CN"] {
            assert!(message.contains(tag), "{tag} in {message}");
        }
        assert_eq!(run_args("--lang all --out x").langs.len(), 6);
        assert!(refused("--lang all").contains("--out"));
    }

    /// Sizes that would allocate gigabytes are refused; a scale over 4 is capped with a warning.
    #[test]
    fn huge_sizes_are_refused() {
        assert!(refused("--width 8193").contains("8192"));
        assert!(refused("--width 4097 --scale 2").contains("8192"));
        assert!(refused("--width 0").contains("--width"));
        assert!(refused("--scale 0").contains("--scale"));
        assert!(refused("--width 99999999999").contains("--width"), "no overflow");
        let capped = run_args("--scale 9 --width 1000 --height 800");
        assert_eq!(capped.scale, 4);
        assert!(capped.warnings.iter().any(|w| w.contains("capped")));
        assert!(refused("--port 70000").contains("port"));
        assert!(refused("--host nowhere").contains("IP"));
        assert!(refused("--width").contains("needs a value"));
        assert!(refused("--frobnicate").contains("unknown"));
    }

    /// `--help` prints the usage and exits 0; a mistake exits 2.
    #[test]
    fn help_exits_zero_and_mistakes_exit_two() {
        assert_eq!(parse(&args("--scene mayor --help")), Ok(Parsed::Help));
        assert_eq!(run_subcommand(&args("--help"), None), 0);
        assert_eq!(run_subcommand(&args("--nope"), None), 2);
        assert_eq!(main_legacy(args("ui-preview -h")), 0, "the program name is skipped");
        for flag in ["--theme", "--mod", "--port", "--host", "--open", "--scene", "--out", "--shot", "--lang"] {
            assert!(USAGE.contains(flag), "{flag}");
        }
    }

    /// The older `ui-preview` flags still work: `--watch <dir>` is a watched theme folder, `--serve` serves.
    #[test]
    fn legacy_flags_map() {
        let dir = tempfile::tempdir().unwrap();
        let read =
            run_args(&format!("--watch {} --serve --port 0 --out {}/o", dir.path().display(), dir.path().display()));
        assert_eq!(read.theme, ThemeSource::Dir(dir.path().to_path_buf()));
        assert!(read.watch && read.serve && read.server() && read.batch());
        assert_eq!(read.port, 0);
        assert_eq!(watch_roots(&read), Some(vec![dir.path().to_path_buf()]));
        assert_eq!(watch_roots(&run_args("--theme default")), None, "a built-in theme is not watched");
    }

    /// Listening beyond the loopback address warns that the API has no authentication.
    #[test]
    fn non_loopback_host_warns() {
        let public = run_args("--host 0.0.0.0");
        assert!(public.warnings.iter().any(|w| w.contains("no authentication")), "{:?}", public.warnings);
        assert!(run_args("--host ::1").warnings.is_empty());
        assert!(run_args("--host 0.0.0.0 --out x").warnings.is_empty(), "batch mode listens nowhere");
    }

    /// `--shot` writes one PNG of the asked size; `--lang all` writes one folder per language with a report.
    #[test]
    fn shot_and_every_language_write_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("god.png");
        let code =
            run_subcommand(&args(&format!("--scene god --width 640 --height 400 --shot {}", shot.display())), None);
        assert_eq!(code, 0);
        let decoder = png::Decoder::new(std::io::Cursor::new(std::fs::read(&shot).unwrap()));
        let info = decoder.read_info().unwrap().info().clone();
        assert_eq!((info.width, info.height), (640, 400));

        let out = dir.path().join("langs");
        let line = format!("--scene options-mods --lang all --width 800 --height 600 --out {}", out.display());
        assert_eq!(run_subcommand(&args(&line), None), 0);
        for locale in Locale::ALL {
            assert!(out.join(locale.tag()).join("options-mods.png").is_file(), "{}", locale.tag());
        }
        let report: Value = serde_json::from_slice(&std::fs::read(out.join("report.json")).unwrap()).unwrap();
        let scenes = report["scenes"].as_array().unwrap();
        assert_eq!(scenes.len(), 6);
        assert_eq!(scenes[1]["locale"], "pt-BR");
        assert_eq!(scenes[1]["png"], "pt-BR/options-mods.png");
        assert_eq!(report["size"]["width"], 800);
    }
}
