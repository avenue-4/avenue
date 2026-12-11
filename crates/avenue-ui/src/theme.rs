//! Themes: folders of plain text files stacked over the built-in Avenue Core.
//!
//! ```text
//! Avenue Core (built into the game, always there)
//!   tokens.css, base.css, templates/*.html, icons/*.svg, a font
//!         ^ inherits everything; overrides only what it wants
//! Theme (built in, or a folder)          theme.toml or mod.toml
//!   tokens.css | tokens.scss             tier 1: colours, radii, fonts
//!   theme.css  | theme.scss              tier 1: extra rules
//!   templates/<name>.html                tier 2: replaces or extends ONE Core template
//!   icons/<name>.svg, fonts/*.ttf|otf|woff2
//!   tex/*.png|jpg|webp|svg               pictures the stylesheets name with url(tex/...)
//!   <name>.toml                          settings the game reads itself (minimap.toml: the minimap's look)
//!         ^
//! Mods                                   [[ui.fragment]] slot = "panel", entry = "ui/zone-tools.html"
//! ```
//!
//! A template, an icon or a token is looked up by name from the top layer down, so whatever a theme does not
//! have comes from the layer below. A theme file that fails to load is reported ([`ThemeSet::errors`]) and
//! skipped: the layer below shows through and the HUD never breaks.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::template::Template;

/// The parsed form of a theme's data file ([`ThemeSet::data`], [`parse_data`]).
pub use toml::{Table as DataTable, Value as DataValue};

/// The id of the built-in base layer.
pub const CORE_ID: &str = "core";
/// The id of the game's default HUD theme, the one that has the controls of both the city and the region:
/// `--ui-theme default`. Its older name, [`CONSOLE_ALIAS`], names it too.
pub const DEFAULT_THEME: &str = "default";
/// The default theme's older name, still accepted wherever a theme is named (`--ui-theme`, `extends`, a mod's
/// `[ui] theme`).
pub const CONSOLE_ALIAS: &str = "console";
/// The built-in theme an unknown id falls back to.
pub const FALLBACK_THEME: &str = "modern-l";
/// The built-in theme a theme folder builds on when its manifest names none: the default theme.
pub const DEFAULT_EXTENDS: &str = DEFAULT_THEME;
/// The slots a mod fragment may go into. Every theme places the first seven; the default theme also places `key-bar`
/// (the right end of the key bar), `mayor-view` (where the mayor panel shows its view), `status-strip` (the readouts
/// of the bottom strip) and `region-top` (the top strip over the region).
pub const SLOTS: [&str; 11] = [
    "left-rail",
    "toolbar",
    "panel",
    "query-card",
    "top-right",
    "toast",
    "overlay",
    "key-bar",
    "mayor-view",
    "status-strip",
    "region-top",
];

/// A problem with a theme or a template, shown to the player as a toast and written to the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiError {
    /// The theme or mod the problem is in.
    pub source: String,
    /// The file, relative to the theme's folder, when there is one.
    pub file: String,
    pub line: usize,
    pub message: String,
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.source)?;
        if !self.file.is_empty() {
            write!(f, "/{}", self.file)?;
        }
        if self.line > 0 {
            write!(f, ":{}", self.line)?;
        }
        write!(f, ": {}", self.message)
    }
}

impl std::error::Error for UiError {}

/// One stylesheet, with the cascade layer it belongs to (`core`, `theme` or `mod`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleSheet {
    pub layer: String,
    /// Where it came from, for messages.
    pub name: String,
    pub css: String,
}

/// A font file's bytes (`.ttf`, `.otf` or `.woff2`).
#[derive(Clone, PartialEq, Eq)]
pub struct FontAsset {
    pub name: String,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

impl fmt::Debug for FontAsset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FontAsset({}, {} bytes)", self.name, self.bytes.len())
    }
}

/// A picture a theme's stylesheets point at with `url(...)`, by its path inside the theme (`tex/grain.png`).
#[derive(Clone, PartialEq, Eq)]
pub struct ThemeAsset {
    pub path: String,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

impl fmt::Debug for ThemeAsset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ThemeAsset({}, {} bytes)", self.path, self.bytes.len())
    }
}

/// `[[ui.fragment]]`: a piece of UI a mod puts into a slot.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FragmentManifest {
    pub slot: String,
    pub entry: String,
}

/// The `[ui]` table of a manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UiManifest {
    /// The theme this one builds on (default: [`DEFAULT_EXTENDS`]). Only built-in themes can be extended.
    pub extends: Option<String>,
    /// Stylesheets in cascade order (default: `tokens.css|scss`, then `theme.css|scss`, whichever exist).
    pub css: Vec<String>,
    /// Sass stylesheets, compiled in memory, after `css`.
    pub scss: Vec<String>,
    /// The templates folder (default: `templates`).
    pub templates: Option<String>,
    /// Font files (default: every font in `fonts`).
    pub fonts: Vec<String>,
    /// The icons folder (default: `icons`).
    pub icons: Option<String>,
    /// The pictures folder (default: `tex`), named from the stylesheets as `url(tex/<file>)`.
    pub textures: Option<String>,
    pub fragment: Vec<FragmentManifest>,
}

/// A theme's or a mod's manifest (`theme.toml` or `mod.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ThemeManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// `ui-theme` for a theme.
    pub kind: String,
    pub ui: UiManifest,
    // The shorthand a pure theme may use: the `[ui]` keys at the top level.
    pub extends: Option<String>,
    pub css: Vec<String>,
    pub scss: Vec<String>,
    pub templates: Option<String>,
    pub fonts: Vec<String>,
}

impl ThemeManifest {
    /// Reads a manifest; the top-level shorthand keys are folded into `ui`.
    pub fn parse(text: &str) -> Result<ThemeManifest, String> {
        let mut manifest: ThemeManifest = toml::from_str(text).map_err(|e| e.message().to_owned())?;
        if manifest.id.is_empty() {
            return Err("the manifest has no \"id\"".into());
        }
        if !manifest.id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
            return Err(format!("the id {:?} may only use letters, digits, '-', '_' and '.'", manifest.id));
        }
        let ui = &mut manifest.ui;
        ui.extends = ui.extends.take().or(manifest.extends.take());
        ui.templates = ui.templates.take().or(manifest.templates.take());
        ui.css.append(&mut manifest.css);
        ui.scss.append(&mut manifest.scss);
        ui.fonts.append(&mut manifest.fonts);
        for fragment in &ui.fragment {
            if !SLOTS.contains(&fragment.slot.as_str()) {
                return Err(format!("unknown slot {:?}: the slots are {}", fragment.slot, SLOTS.join(", ")));
            }
        }
        Ok(manifest)
    }
}

/// The path of an asset `relative` names inside `root`, or why it is refused.
///
/// A theme may only read its own folder: an absolute path, a `..` that leaves the folder, and a symlink that
/// points outside are all refused. The file must exist.
pub fn resolve_asset_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let rel = Path::new(relative);
    if relative.is_empty() || relative.contains('\0') {
        return Err("empty path".into());
    }
    // A Windows drive or UNC path is absolute wherever the game runs.
    if rel.is_absolute() || relative.starts_with(['/', '\\']) || relative.as_bytes().get(1) == Some(&b':') {
        return Err(format!("{relative:?} is absolute: paths are relative to the theme's folder"));
    }
    let mut depth = 0usize;
    for part in relative.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                depth = depth.checked_sub(1).ok_or_else(|| format!("{relative:?} leaves the theme's folder"))?;
            }
            _ => depth += 1,
        }
    }
    if rel.components().any(|c| matches!(c, Component::Prefix(_) | Component::RootDir)) {
        return Err(format!("{relative:?} is absolute: paths are relative to the theme's folder"));
    }
    let joined = root.join(relative.replace('\\', "/"));
    // Symlinks resolved: the real file must still be under the real root.
    let real_root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let real = joined.canonicalize().map_err(|e| format!("{relative}: {e}"))?;
    if !real.starts_with(&real_root) {
        return Err(format!("{relative:?} points outside the theme's folder"));
    }
    Ok(real)
}

/// The largest text file of a theme (stylesheet, template, icon, data file, fragment) read into memory.
pub const MAX_THEME_TEXT_BYTES: u64 = 2 << 20;
/// The largest binary file of a theme (picture, font) read into memory.
pub const MAX_THEME_BINARY_BYTES: u64 = 16 << 20;
/// How long a Sass compile may take before it is given up.
pub const SCSS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// The most CSS a Sass compile may produce, in bytes.
pub const MAX_SCSS_OUTPUT_BYTES: usize = 4 << 20;
/// How many timed-out compiles (threads that cannot be stopped) are put up with before Sass is refused.
const MAX_ABANDONED_SCSS: usize = 2;

static ABANDONED_SCSS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Reads at most `limit` bytes of a file; a larger file is an error and is never loaded whole.
fn read_capped(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} is over the {limit} byte limit for a theme file", path.display()));
    }
    Ok(bytes)
}

/// A theme's text file, read with [`MAX_THEME_TEXT_BYTES`] as the limit.
fn read_text(path: &Path) -> Result<String, String> {
    String::from_utf8(read_capped(path, MAX_THEME_TEXT_BYTES)?).map_err(|_| format!("{} is not UTF-8", path.display()))
}

/// A theme's binary file, read with [`MAX_THEME_BINARY_BYTES`] as the limit.
fn read_binary(path: &Path) -> Result<Vec<u8>, String> {
    read_capped(path, MAX_THEME_BINARY_BYTES)
}

/// Compiles Sass to CSS in memory. Imports are not followed: a theme's stylesheet is one file, and the compiler
/// is given no filesystem. The compile runs on its own thread and is given up after [`SCSS_TIMEOUT`] (an endless
/// `@while` in a theme must not hang the game); its output is held to [`MAX_SCSS_OUTPUT_BYTES`].
pub fn compile_scss(source: &str) -> Result<String, String> {
    compile_scss_within(source, SCSS_TIMEOUT)
}

fn compile_scss_within(source: &str, timeout: std::time::Duration) -> Result<String, String> {
    use std::sync::atomic::Ordering;
    if source.len() as u64 > MAX_THEME_TEXT_BYTES {
        return Err("the stylesheet is too large".to_owned());
    }
    if ABANDONED_SCSS.load(Ordering::Relaxed) >= MAX_ABANDONED_SCSS {
        return Err("Sass is switched off: earlier compiles did not finish".to_owned());
    }
    let (send, receive) = std::sync::mpsc::channel();
    let source = source.to_owned();
    let spawned = std::thread::Builder::new().name("avenue-scss".to_owned()).spawn(move || {
        let css = grass::from_string(source, &grass::Options::default().fs(&grass::NullFs)).map_err(|e| e.to_string());
        // The receiver may have given up already.
        let _ = send.send(css);
    });
    if let Err(e) = spawned {
        return Err(format!("could not start the Sass compiler: {e}"));
    }
    match receive.recv_timeout(timeout) {
        Ok(Ok(css)) if css.len() > MAX_SCSS_OUTPUT_BYTES => {
            Err(format!("the compiled CSS is over {MAX_SCSS_OUTPUT_BYTES} bytes"))
        }
        Ok(result) => result,
        Err(_) => {
            ABANDONED_SCSS.fetch_add(1, Ordering::Relaxed);
            Err(format!("the Sass compile took more than {} seconds and was given up", timeout.as_secs_f32()))
        }
    }
}

/// The deepest nesting of at-rules a fragment's CSS may have; deeper blocks are dropped.
const MAX_CSS_NESTING: usize = 8;

/// Removes `/* ... */` comments (outside strings), so a `;`, `{` or `}` hidden in one cannot move a rule's edges.
fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == '\\' {
                    out.extend(chars.next());
                } else if c == q {
                    quote = None;
                }
            }
            None if c == '/' && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for d in chars.by_ref() {
                    if last == '*' && d == '/' {
                        break;
                    }
                    last = d;
                }
                out.push(' ');
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
                out.push(c);
            }
        }
    }
    out
}

/// Where the block that opens at `open` (a `{`) ends: the matching `}`, skipping braces inside strings.
fn matching_brace(css: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in css[open..].char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Rewrites a fragment's CSS so that its rules only match inside elements carrying `scope_attr`
/// (e.g. `[data-av-fragment="road_zone_qol"]`): one mod's `.grid` cannot restyle another's.
#[must_use]
pub fn scope_css(css: &str, scope_attr: &str) -> String {
    let css = strip_css_comments(css);
    let mut out = String::with_capacity(css.len() + 64);
    scope_block(&css, scope_attr, &mut out, 0);
    out
}

/// Copies `text`, which holds no block, leaving out each `@import` statement.
fn push_statements(text: &str, out: &mut String) {
    for piece in text.split_inclusive(';') {
        if !piece.trim_start().to_ascii_lowercase().starts_with("@import") {
            out.push_str(piece);
        }
    }
}

fn scope_block(css: &str, scope: &str, out: &mut String, nesting: usize) {
    let mut rest = css;
    loop {
        let Some(open) = rest.find('{') else {
            push_statements(rest, out);
            return;
        };
        // A statement before the block (`@charset ...;`) is copied as it is, but `@import` could load a file from
        // outside the fragment, so it is left out.
        let prelude_start = rest[..open].rfind([';', '}']).map_or(0, |i| i + 1);
        push_statements(&rest[..prelude_start], out);
        let prelude = &rest[prelude_start..open];
        let Some(close) = matching_brace(rest, open) else {
            // An unfinished block is dropped: it must not swallow what a later rule closes.
            return;
        };
        let body = &rest[open + 1..close];
        let head = prelude.trim();
        let at_rule = head.to_ascii_lowercase();
        if at_rule.starts_with("@scope") || (at_rule.starts_with('@') && nesting >= MAX_CSS_NESTING) {
            // `@scope` re-roots the selectors inside it, and a block this deep is not a real stylesheet: dropped.
        } else if ["@media", "@supports", "@layer", "@container"].iter().any(|name| at_rule.starts_with(name)) {
            out.push_str(prelude);
            out.push('{');
            scope_block(body, scope, out, nesting + 1);
            out.push('}');
        } else if head.starts_with('@') {
            // @keyframes, @font-face: no selectors inside.
            out.push_str(prelude);
            out.push('{');
            out.push_str(body);
            out.push('}');
        } else {
            let leading = &prelude[..prelude.len() - prelude.trim_start().len()];
            out.push_str(leading);
            let scoped: Vec<String> = head
                .split(',')
                .map(|selector| {
                    let selector = selector.trim();
                    match selector.strip_prefix(":scope") {
                        Some(tail) => format!("{scope}{tail}"),
                        None => format!("{scope} {selector}"),
                    }
                })
                .collect();
            out.push_str(&scoped.join(", "));
            out.push_str(" {");
            out.push_str(body);
            out.push('}');
        }
        rest = &rest[close + 1..];
    }
}

/// The custom properties (`--name: value;`) a stylesheet declares, last declaration winning.
fn collect_tokens(css: &str, tokens: &mut BTreeMap<String, String>) {
    let mut rest = css;
    while let Some(start) = rest.find("--") {
        rest = &rest[start..];
        let name_len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
        let (name, after) = rest.split_at(name_len);
        let after_trim = after.trim_start();
        if name.len() > 2
            && let Some(value) = after_trim.strip_prefix(':')
        {
            let end = value.find([';', '}']).unwrap_or(value.len());
            tokens.insert(name.to_owned(), value[..end].trim().to_owned());
        }
        rest = after;
    }
}

/// A mod's fragment, ready to render.
#[derive(Clone, Debug, PartialEq)]
pub struct Fragment {
    pub mod_id: String,
    pub slot: String,
    pub template: Template,
}

/// One layer of the stack: the Core, a built-in theme, or a theme folder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeLayer {
    pub id: String,
    pub name: String,
    pub styles: Vec<StyleSheet>,
    pub templates: HashMap<String, Template>,
    pub icons: HashMap<String, String>,
    pub fonts: Vec<FontAsset>,
    /// Pictures by their path inside the theme.
    pub assets: HashMap<String, ThemeAsset>,
    /// Settings files the game reads itself (`minimap.toml`), by file name.
    pub data: HashMap<String, String>,
}

/// The layers in use, bottom (Core) first, plus the mods' fragments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeSet {
    pub layers: Vec<ThemeLayer>,
    pub fragments: Vec<Fragment>,
    /// The mods' scoped styles.
    pub mod_styles: Vec<StyleSheet>,
    /// What went wrong while loading; the set is usable all the same.
    pub errors: Vec<UiError>,
    tokens: BTreeMap<String, String>,
}

macro_rules! embedded {
    ($dir:literal, [$($file:literal),* $(,)?]) => {
        &[$(($file, include_str!(concat!("../assets/", $dir, "/", $file)))),*]
    };
}

macro_rules! embedded_bytes {
    ($dir:literal, [$($file:literal),* $(,)?]) => {
        &[$(($file, include_bytes!(concat!("../assets/", $dir, "/", $file)) as &[u8])),*]
    };
}

mod console;

/// A theme built into the game: its files are compiled in, listed by name.
struct BuiltinTheme {
    id: &'static str,
    name: &'static str,
    /// The cascade layer its stylesheets go into.
    layer: &'static str,
    styles: &'static [(&'static str, &'static str)],
    templates: &'static [(&'static str, &'static str)],
    icons: &'static [(&'static str, &'static str)],
    fonts: &'static [(&'static str, &'static [u8])],
    /// Pictures, by their path inside the theme (`tex/grain.png`).
    assets: &'static [(&'static str, &'static [u8])],
    /// Settings files the game reads itself, by file name (`minimap.toml`).
    data: &'static [(&'static str, &'static str)],
}

/// The Core's files, built into the game.
const CORE: BuiltinTheme = BuiltinTheme {
    id: CORE_ID,
    name: "Avenue Core",
    layer: "core",
    styles: embedded!("core", ["tokens.css", "base.css"]),
    templates: embedded!(
        "core/templates",
        [
            "hud.html",
            "status-bar.html",
            "map-dock.html",
            "city-dock.html",
            "query-card.html",
            "toasts.html",
            "modal.html",
            "av-panel.html",
            "av-button.html",
            "av-toggle.html",
            "av-slider.html",
        ]
    ),
    icons: embedded!(
        "core/icons",
        [
            "speed-0.svg",
            "speed-1.svg",
            "speed-2.svg",
            "speed-3.svg",
            "zoom-in.svg",
            "zoom-out.svg",
            "rotate-cw.svg",
            "rotate-ccw.svg",
            "mode-god.svg",
            "mode-mayor.svg",
            "mode-mysim.svg",
            "close.svg",
            "coin.svg",
            "people.svg",
            "query.svg",
            "bulldoze.svg",
            "zone.svg",
            "road.svg",
            "alert.svg",
        ]
    ),
    fonts: embedded_bytes!("fonts", ["Figtree.ttf"]),
    assets: &[],
    data: &[],
};

/// The built-in themes. The first is the fallback for an unknown id.
const BUILTIN_THEMES: &[BuiltinTheme] = &[
    BuiltinTheme {
        id: FALLBACK_THEME,
        name: "Modern L",
        layer: "theme",
        styles: embedded!("themes/modern-l", ["tokens.css", "theme.css"]),
        templates: &[],
        icons: &[],
        fonts: &[],
        assets: &[],
        data: &[],
    },
    console::THEME,
];

const FONT_EXTENSIONS: [&str; 4] = ["ttf", "otf", "woff2", "woff"];
const PICTURE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "svg"];

fn in_layer(layer: &str, css: &str) -> String {
    // A stylesheet that manages its own layers is left alone.
    if css.contains("@layer") { css.to_owned() } else { format!("@layer {layer} {{\n{css}\n}}\n") }
}

impl BuiltinTheme {
    /// The theme as a layer. Its files were checked when they were written, but a broken template is still
    /// reported rather than trusted.
    fn layer(&self, errors: &mut Vec<UiError>) -> ThemeLayer {
        let mut layer = ThemeLayer { id: self.id.into(), name: self.name.into(), ..ThemeLayer::default() };
        for (file, css) in self.styles {
            layer.styles.push(StyleSheet {
                layer: self.layer.into(),
                name: format!("{}/{file}", self.id),
                css: in_layer(self.layer, css),
            });
        }
        for (file, source) in self.templates {
            let name = file.trim_end_matches(".html");
            match Template::parse(source) {
                Ok(template) => {
                    layer.templates.insert(name.to_owned(), template);
                }
                Err(e) => errors.push(UiError {
                    source: self.id.into(),
                    file: format!("templates/{file}"),
                    line: e.line,
                    message: e.message,
                }),
            }
        }
        for (file, svg) in self.icons {
            layer.icons.insert(file.trim_end_matches(".svg").to_owned(), (*svg).to_owned());
        }
        for (file, bytes) in self.fonts {
            layer.fonts.push(FontAsset { name: (*file).into(), bytes: std::sync::Arc::new(bytes.to_vec()) });
        }
        for (path, bytes) in self.assets {
            layer.assets.insert(
                (*path).into(),
                ThemeAsset { path: (*path).into(), bytes: std::sync::Arc::new(bytes.to_vec()) },
            );
        }
        for (file, text) in self.data {
            layer.data.insert((*file).into(), (*text).into());
        }
        layer
    }
}

/// The manifest files of a theme folder: everything else ending in `.toml` is a data file.
const MANIFESTS: [&str; 2] = ["theme.toml", "mod.toml"];

/// Parses a theme's data file (TOML).
pub fn parse_data(text: &str) -> Result<DataTable, String> {
    text.parse::<DataTable>().map_err(|e| e.message().to_owned())
}

impl ThemeSet {
    /// The Core alone: what every theme stands on.
    #[must_use]
    pub fn core() -> ThemeSet {
        let mut errors = Vec::new();
        let layer = CORE.layer(&mut errors);
        let mut set = ThemeSet { layers: vec![layer], errors, ..ThemeSet::default() };
        set.refresh_tokens();
        set
    }

    /// The built-in theme `name` stands for: [`CONSOLE_ALIAS`] is the default theme; any other name is itself.
    #[must_use]
    pub fn builtin_id(name: &str) -> &str {
        if name == CONSOLE_ALIAS { DEFAULT_THEME } else { name }
    }

    /// The Core plus a built-in theme, by id or by [`CONSOLE_ALIAS`]. An unknown id gives the fallback theme and an
    /// error.
    #[must_use]
    pub fn builtin(id: &str) -> ThemeSet {
        let mut set = ThemeSet::core();
        let id = ThemeSet::builtin_id(id);
        if id == CORE_ID {
            return set;
        }
        let found = BUILTIN_THEMES.iter().find(|theme| theme.id == id);
        if found.is_none() {
            set.errors.push(UiError {
                source: id.to_owned(),
                file: String::new(),
                line: 0,
                message: format!("no built-in theme {id:?}: using {FALLBACK_THEME}"),
            });
        }
        let theme = found.unwrap_or(&BUILTIN_THEMES[0]);
        let layer = theme.layer(&mut set.errors);
        set.layers.push(layer);
        set.refresh_tokens();
        set
    }

    /// The ids and names of the built-in themes, the fallback first.
    #[must_use]
    pub fn builtin_themes() -> Vec<(&'static str, &'static str)> {
        BUILTIN_THEMES.iter().map(|theme| (theme.id, theme.name)).collect()
    }

    /// Whether `id` names a built-in theme ([`CONSOLE_ALIAS`] included).
    #[must_use]
    pub fn is_builtin(id: &str) -> bool {
        let id = ThemeSet::builtin_id(id);
        id == CORE_ID || BUILTIN_THEMES.iter().any(|theme| theme.id == id)
    }

    /// A theme folder over the built-in theme it extends. Whatever fails to load is in [`ThemeSet::errors`]; in
    /// the worst case the result is the built-in theme alone.
    #[must_use]
    pub fn load_dir(dir: &Path) -> ThemeSet {
        let fallback_id = dir.file_name().map_or_else(|| "theme".to_owned(), |n| n.to_string_lossy().into_owned());
        let manifest_text = MANIFESTS.iter().find_map(|file| Some((*file, read_text(&dir.join(file)).ok()?)));
        let (manifest, manifest_error) = match manifest_text.map(|(file, text)| (file, ThemeManifest::parse(&text))) {
            Some((_, Ok(manifest))) => (manifest, None),
            // The problem is reported under the manifest's own name: `theme.toml` or `mod.toml`.
            Some((file, Err(e))) => {
                (ThemeManifest { id: fallback_id.clone(), ..ThemeManifest::default() }, Some((file, e)))
            }
            // A folder of CSS files without a manifest is a theme too.
            None => (ThemeManifest { id: fallback_id.clone(), ..ThemeManifest::default() }, None),
        };
        let mut set = ThemeSet::builtin(manifest.ui.extends.as_deref().unwrap_or(DEFAULT_EXTENDS));
        let id = manifest.id.clone();
        let error = |file: &str, line: usize, message: String| UiError {
            source: id.clone(),
            file: file.to_owned(),
            line,
            message,
        };
        if let Some((file, e)) = manifest_error {
            set.errors.push(error(file, 0, e));
        }
        let ui = &manifest.ui;
        // `ui/` holds the files when it exists (the layout of a mod), else the folder itself.
        let base = if dir.join("ui").is_dir() { "ui/" } else { "" };
        let mut layer = ThemeLayer {
            id: id.clone(),
            name: if manifest.name.is_empty() { id.clone() } else { manifest.name.clone() },
            ..ThemeLayer::default()
        };

        let mut sheets: Vec<String> = ui.css.iter().chain(&ui.scss).cloned().collect();
        if sheets.is_empty() {
            for stem in ["tokens", "theme"] {
                for ext in ["css", "scss"] {
                    let rel = format!("{base}{stem}.{ext}");
                    if dir.join(&rel).is_file() {
                        sheets.push(rel);
                    }
                }
            }
        }
        for rel in &sheets {
            let css = resolve_asset_path(dir, rel)
                .and_then(|path| read_text(&path))
                .and_then(|text| if rel.ends_with(".scss") { compile_scss(&text) } else { Ok(text) });
            match css {
                Ok(css) => layer.styles.push(StyleSheet {
                    layer: "theme".into(),
                    name: format!("{id}/{rel}"),
                    css: in_layer("theme", &css),
                }),
                Err(e) => set.errors.push(error(rel, 0, e)),
            }
        }

        let files_in = |rel: &str| -> Vec<(String, PathBuf)> {
            let Ok(folder) = resolve_asset_path(dir, rel) else { return Vec::new() };
            let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| Some((entry.file_name().to_str()?.to_owned(), entry.path())))
                .collect();
            files.sort();
            files
        };
        let templates_dir = ui.templates.clone().unwrap_or_else(|| format!("{base}templates"));
        for (file, _) in files_in(&templates_dir) {
            let Some(name) = file.strip_suffix(".html") else { continue };
            let rel = format!("{templates_dir}/{file}");
            let parsed = resolve_asset_path(dir, &rel)
                .and_then(|path| read_text(&path))
                .map_err(|e| (0, e))
                .and_then(|text| Template::parse(&text).map_err(|e| (e.line, e.message)));
            match parsed {
                Ok(template) => {
                    layer.templates.insert(name.to_owned(), template);
                }
                // The layer below keeps showing its own template of that name.
                Err((line, message)) => set.errors.push(error(&rel, line, message)),
            }
        }
        let icons_dir = ui.icons.clone().unwrap_or_else(|| format!("{base}icons"));
        for (file, _) in files_in(&icons_dir) {
            let Some(name) = file.strip_suffix(".svg") else { continue };
            let rel = format!("{icons_dir}/{file}");
            match resolve_asset_path(dir, &rel).and_then(|p| read_text(&p)) {
                Ok(svg) => {
                    layer.icons.insert(name.to_owned(), svg);
                }
                Err(e) => set.errors.push(error(&rel, 0, e)),
            }
        }
        let textures_dir = ui.textures.clone().unwrap_or_else(|| format!("{base}tex"));
        for (file, _) in files_in(&textures_dir) {
            let lower = file.to_ascii_lowercase();
            if !PICTURE_EXTENSIONS.iter().any(|ext| lower.ends_with(&format!(".{ext}"))) {
                continue;
            }
            let rel = format!("{textures_dir}/{file}");
            match resolve_asset_path(dir, &rel).and_then(|p| read_binary(&p)) {
                Ok(bytes) => {
                    // Named as the stylesheets name it: `tex/<file>`, whatever the folder is called.
                    let path = format!("tex/{file}");
                    layer.assets.insert(path.clone(), ThemeAsset { path, bytes: std::sync::Arc::new(bytes) });
                }
                Err(e) => set.errors.push(error(&rel, 0, e)),
            }
        }
        for (file, path) in files_in(if base.is_empty() { "." } else { base }) {
            let toml = Path::new(&file).extension().is_some_and(|e| e.eq_ignore_ascii_case("toml"));
            if !toml || MANIFESTS.contains(&file.as_str()) || !path.is_file() {
                continue;
            }
            let rel = format!("{base}{file}");
            // A data file that does not parse is reported, and the layer below keeps giving its own.
            let text = resolve_asset_path(dir, &rel)
                .and_then(|p| read_text(&p))
                .and_then(|text| parse_data(&text).map(|_| text));
            match text {
                Ok(text) => {
                    layer.data.insert(file, text);
                }
                Err(e) => set.errors.push(error(&rel, 0, e)),
            }
        }
        let mut fonts = ui.fonts.clone();
        if fonts.is_empty() {
            let fonts_dir = format!("{base}fonts");
            fonts = files_in(&fonts_dir)
                .into_iter()
                .filter(|(file, _)| FONT_EXTENSIONS.iter().any(|ext| file.to_ascii_lowercase().ends_with(ext)))
                .map(|(file, _)| format!("{fonts_dir}/{file}"))
                .collect();
        }
        for rel in &fonts {
            match resolve_asset_path(dir, rel).and_then(|p| read_binary(&p)) {
                Ok(bytes) => layer.fonts.push(FontAsset { name: rel.clone(), bytes: std::sync::Arc::new(bytes) }),
                Err(e) => set.errors.push(error(rel, 0, e)),
            }
        }
        set.layers.push(layer);
        set.add_fragments(dir, &manifest);
        set.refresh_tokens();
        set
    }

    /// Adds the `[[ui.fragment]]` entries of a mod's manifest, read from the mod's folder.
    pub fn add_fragments(&mut self, dir: &Path, manifest: &ThemeManifest) {
        for fragment in &manifest.ui.fragment {
            let text = resolve_asset_path(dir, &fragment.entry).and_then(|path| read_text(&path));
            match text {
                Ok(text) => {
                    if let Err(e) = self.add_fragment(&manifest.id, &fragment.slot, &text) {
                        self.errors.push(UiError { file: fragment.entry.clone(), ..e });
                    }
                }
                // A file that cannot be read has no line to point at.
                Err(message) => self.errors.push(UiError {
                    source: manifest.id.clone(),
                    file: fragment.entry.clone(),
                    line: 0,
                    message,
                }),
            }
        }
    }

    /// Adds one fragment from its source. Its `<style>` is scoped to the fragment and joins the `mod` layer.
    pub fn add_fragment(&mut self, mod_id: &str, slot: &str, source: &str) -> Result<(), UiError> {
        let error =
            |line: usize, message: String| UiError { source: mod_id.to_owned(), file: String::new(), line, message };
        if !SLOTS.contains(&slot) {
            return Err(error(0, format!("unknown slot {slot:?}: the slots are {}", SLOTS.join(", "))));
        }
        let template = Template::parse(source).map_err(|e| error(e.line, e.message))?;
        if !template.style.trim().is_empty() {
            let scoped = scope_css(&template.style, &format!("[data-av-fragment=\"{mod_id}\"]"));
            self.mod_styles.push(StyleSheet {
                layer: "mod".into(),
                name: format!("{mod_id}/{slot}"),
                css: in_layer("mod", &scoped),
            });
        }
        self.fragments.push(Fragment { mod_id: mod_id.to_owned(), slot: slot.to_owned(), template });
        Ok(())
    }

    /// Collects the design tokens again: call after changing a layer's styles by hand.
    pub fn refresh_tokens(&mut self) {
        let mut tokens = BTreeMap::new();
        for sheet in self.layers.iter().flat_map(|l| &l.styles) {
            collect_tokens(&sheet.css, &mut tokens);
        }
        self.tokens = tokens;
    }

    /// The id of the top theme.
    #[must_use]
    pub fn id(&self) -> &str {
        self.layers.last().map_or(CORE_ID, |l| l.id.as_str())
    }

    /// The template `name` in the highest layer below `below` that has it, with that layer's index.
    #[must_use]
    pub fn template(&self, name: &str, below: usize) -> Option<(usize, &Template)> {
        self.layers[..below.min(self.layers.len())]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, layer)| layer.templates.get(name).map(|t| (i, t)))
    }

    /// The data file `name` (`minimap.toml`) from the highest layer that has it.
    #[must_use]
    pub fn data(&self, name: &str) -> Option<&str> {
        self.layers.iter().rev().find_map(|layer| layer.data.get(name).map(String::as_str))
    }

    /// The icon `name` from the highest layer that has it.
    #[must_use]
    pub fn icon(&self, name: &str) -> Option<&str> {
        self.layers.iter().rev().find_map(|layer| layer.icons.get(name).map(String::as_str))
    }

    /// A design token's value (`--av-ink`), `var()` references followed.
    #[must_use]
    pub fn token(&self, name: &str) -> Option<String> {
        let mut value = self.tokens.get(name)?.clone();
        for _ in 0..8 {
            let Some(inner) = value.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) else { break };
            let (reference, fallback) = match inner.split_once(',') {
                Some((reference, fallback)) => (reference.trim(), Some(fallback.trim())),
                None => (inner.trim(), None),
            };
            value = match (self.tokens.get(reference), fallback) {
                (Some(v), _) => v.clone(),
                (None, Some(fallback)) => fallback.to_owned(),
                (None, None) => return None,
            };
        }
        Some(value)
    }

    /// Every stylesheet in cascade order: the layer declaration, the Core, the themes, the mods.
    #[must_use]
    pub fn stylesheets(&self) -> Vec<StyleSheet> {
        let mut out =
            vec![StyleSheet { layer: String::new(), name: "layers".into(), css: "@layer core, theme, mod;\n".into() }];
        out.extend(self.layers.iter().flat_map(|l| l.styles.iter().cloned()));
        out.extend(self.mod_styles.iter().cloned());
        out
    }

    /// Every font, the Core's first.
    #[must_use]
    pub fn fonts(&self) -> Vec<FontAsset> {
        self.layers.iter().flat_map(|l| l.fonts.iter().cloned()).collect()
    }

    /// Every picture, the top layer's version of each path.
    #[must_use]
    pub fn assets(&self) -> Vec<ThemeAsset> {
        let mut by_path: BTreeMap<&str, &ThemeAsset> = BTreeMap::new();
        for layer in &self.layers {
            for (path, asset) in &layer.assets {
                by_path.insert(path.as_str(), asset);
            }
        }
        by_path.into_values().cloned().collect()
    }

    /// The names of all templates, with the layer each resolves to: the table a theme author's docs are made of.
    #[must_use]
    pub fn template_names(&self) -> BTreeMap<String, String> {
        let mut names = BTreeMap::new();
        for layer in &self.layers {
            for name in layer.templates.keys() {
                names.insert(name.clone(), layer.id.clone());
            }
        }
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The built-in files must all load: a broken Core template would take the fallback away from every theme.
    #[test]
    fn the_core_and_the_fallback_theme_load_clean() {
        let set = ThemeSet::builtin(FALLBACK_THEME);
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.id(), FALLBACK_THEME);
        assert_eq!(set.layers.len(), 2);
        for name in ["hud", "status-bar", "map-dock", "city-dock", "av-panel", "av-toggle", "av-slider", "av-button"] {
            assert!(set.template(name, usize::MAX).is_some(), "the Core has no template {name}");
        }
        // The templates are the real Core ones, not stand-ins: the HUD they render carries the hooks the game attaches
        // to (the minimap view, the speed buttons, the click bindings).
        let mut state = crate::UiStateSnapshot::default();
        state.speed = 2;
        let (tree, errors) = crate::render::Renderer::default().render(&set, &state.to_value());
        assert_eq!(errors, Vec::new());
        let html = tree.to_html();
        for hook in ["data-av-view=\"minimap\"", "av-spd", "data-speed=\"3\"", "data-av-on-click"] {
            assert!(html.contains(hook), "the Core HUD lacks {hook}:\n{html}");
        }
        assert!(set.icon("speed-0").is_some());
        assert_eq!(set.fonts().len(), 1);
        assert!(set.token("--av-ink").is_some());
        let css = set.stylesheets();
        assert_eq!(css[0].css.trim(), "@layer core, theme, mod;");
        assert!(css.iter().any(|s| s.layer == "core") && css.iter().any(|s| s.layer == "theme"));
    }

    /// Tier 1: a theme that is nothing but a tokens file recolours everything. Its values win over the Core's,
    /// and every template still comes from the Core.
    #[test]
    fn a_tokens_only_theme_inherits_every_template() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"noite\"\nname = \"Noite\"\nversion = \"0.1.0\"\nkind = \"ui-theme\"\n");
        write(dir.path(), "tokens.css", ":root { --av-ink: #e8eef5; --av-panel: #161c24; }");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.id(), "noite");
        assert_eq!(set.layers.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), [CORE_ID, DEFAULT_EXTENDS, "noite"]);
        assert_eq!(set.token("--av-ink").as_deref(), Some("#e8eef5"));
        let (layer, _) = set.template("status-bar", usize::MAX).unwrap();
        assert_eq!(set.layers[layer].id, CORE_ID);
        let last = set.stylesheets().pop().unwrap();
        assert!(last.css.starts_with("@layer theme {"), "a theme's CSS goes into the theme layer: {}", last.css);
    }

    /// Tier 2: a theme that ships one template overrides exactly that one; the others still resolve to the Core,
    /// and looking below the theme finds the Core's version of the same template (what `av-extend` builds on).
    #[test]
    fn a_template_override_shadows_one_template_only() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"noite\"\n");
        write(dir.path(), "templates/status-bar.html", "<av-extend template=\"status-bar\"></av-extend>");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        let (top, template) = set.template("status-bar", usize::MAX).unwrap();
        assert_eq!(set.layers[top].id, "noite");
        assert_eq!(template.extends(), Some("status-bar"));
        let (below, _) = set.template("status-bar", top).unwrap();
        assert_eq!(set.layers[below].id, CORE_ID);
        assert_eq!(set.template_names()["map-dock"], CORE_ID);
        assert_eq!(set.template_names()["status-bar"], "noite");
    }

    /// A broken theme file must not break the HUD: the error names the file and the line, and the Core's
    /// template of that name stays in use.
    #[test]
    fn a_broken_template_falls_back_to_the_core() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"broken\"\n");
        write(dir.path(), "templates/status-bar.html", "<div>\n<span>\n</div>");
        write(dir.path(), "theme.scss", ".a { color: ; }}}");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors.len(), 2, "{:?}", set.errors);
        let template_error = set.errors.iter().find(|e| e.file.ends_with("status-bar.html")).unwrap();
        assert_eq!(template_error.line, 3);
        assert_eq!(template_error.to_string(), "broken/templates/status-bar.html:3: </div> closes <span>");
        let (layer, _) = set.template("status-bar", usize::MAX).unwrap();
        assert_eq!(set.layers[layer].id, CORE_ID);
    }

    /// Sass is a convenience: a `.scss` file is compiled in memory (nesting, variables) and the result is CSS.
    #[test]
    fn scss_is_compiled_in_memory() {
        let css = compile_scss("$r: 10px;\n.av-panel { border-radius: $r; &[hidden] { opacity: 0; } }").unwrap();
        assert!(css.contains("border-radius: 10px"));
        assert!(css.contains(".av-panel[hidden]"));
        assert!(compile_scss(".a { color: ; ").is_err());

        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"sassy\"\n");
        write(dir.path(), "theme.scss", "$accent: #5aa2ff;\n:root { --av-accent: #{$accent}; }");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.token("--av-accent").as_deref(), Some("#5aa2ff"));
    }

    #[test]
    fn an_endless_sass_loop_fails_within_the_timeout() {
        let started = std::time::Instant::now();
        let result = compile_scss_within("@while true { .a { color: red; } }", std::time::Duration::from_millis(300));
        assert!(result.is_err(), "{result:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn sass_output_over_the_cap_is_refused() {
        let source = "$s: \"x\";\n@for $i from 1 through 20000 { .a#{$i} { content: \"".to_owned()
            + &"y".repeat(300)
            + "\"; } }";
        let result = compile_scss_within(&source, std::time::Duration::from_secs(20));
        assert!(result.as_ref().is_err_and(|e| e.contains("over")), "{:?}", result.map(|css| css.len()));
    }

    #[test]
    fn a_theme_file_over_the_cap_is_refused_unread() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"huge\"\n");
        write(
            dir.path(),
            "theme.css",
            &format!(".a {{ color: red; }}\n/*{}*/", "x".repeat(MAX_THEME_TEXT_BYTES as usize)),
        );
        let set = ThemeSet::load_dir(dir.path());
        assert!(set.errors.iter().any(|e| e.message.contains("byte limit")), "{:?}", set.errors);
        assert!(read_capped(&dir.path().join("theme.css"), 10).is_err());
        assert!(read_capped(&dir.path().join("theme.toml"), 1000).is_ok());
    }

    #[test]
    fn fragment_css_cannot_escape_through_case_comments_or_scope() {
        let scope = "[f]";
        let scoped = scope_css("@MEDIA (min-width: 1px) { .a { x: y; } }", scope);
        assert!(scoped.contains("[f] .a"), "{scoped}");
        let scoped = scope_css("@Layer base { .a { x: y; } }", scope);
        assert!(scoped.contains("[f] .a"), "{scoped}");
        let scoped = scope_css("@scope (body) { .a { x: y; } } .b { x: y; }", scope);
        assert!(!scoped.contains("@scope") && scoped.contains("[f] .b"), "{scoped}");
        let scoped = scope_css("/*;*/ .a /*}*/ { x: y; } /* { */ .b { x: y; }", scope);
        assert!(scoped.contains("[f] .a") && scoped.contains("[f] .b"), "{scoped}");
        assert!(!scoped.contains("/*"), "{scoped}");
        let scoped = scope_css("@import url(https://x/y.css); .a { content: \"}\"; }", scope);
        assert!(!scoped.contains("@import") && scoped.contains("[f] .a"), "{scoped}");
        let deep = "@media a {".repeat(5000);
        assert!(scope_css(&deep, scope).len() < deep.len(), "a very deep unfinished input is cut, not recursed");
    }

    /// A theme reads its own folder and nothing else: `..`, absolute paths and symlinks that leave it are refused.
    #[test]
    fn asset_paths_cannot_leave_the_theme_folder() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("theme");
        write(&root, "ui/tokens.css", "x");
        write(outer.path(), "secret.txt", "s");
        assert!(resolve_asset_path(&root, "ui/tokens.css").is_ok());
        assert!(resolve_asset_path(&root, "ui/../ui/tokens.css").is_ok());
        assert!(resolve_asset_path(&root, "../secret.txt").is_err());
        assert!(resolve_asset_path(&root, "ui/../../secret.txt").is_err());
        assert!(resolve_asset_path(&root, "/etc/passwd").is_err());
        assert!(resolve_asset_path(&root, "C:\\Windows\\win.ini").is_err());
        assert!(resolve_asset_path(&root, "\\\\server\\share").is_err());
        assert!(resolve_asset_path(&root, "").is_err());
        assert!(resolve_asset_path(&root, "ui/missing.css").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outer.path().join("secret.txt"), root.join("ui/link.css")).unwrap();
            let refused = resolve_asset_path(&root, "ui/link.css").unwrap_err();
            assert!(refused.contains("outside"), "{refused}");
        }
    }

    /// A folder that names no theme to build on gets the default theme, with or without a manifest.
    #[test]
    fn a_missing_extends_means_the_console() {
        for manifest in [Some("id = \"plain\"\n"), None] {
            let dir = tempfile::tempdir().unwrap();
            if let Some(text) = manifest {
                write(dir.path(), "theme.toml", text);
            }
            let set = ThemeSet::load_dir(dir.path());
            assert_eq!(set.layers[1].id, DEFAULT_EXTENDS, "{manifest:?}");
        }
    }

    /// Sass may not read the player's files: an import of a real file fails instead of pulling it in.
    #[test]
    fn scss_cannot_import_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "secret.scss", ".leaked { color: red; }");
        let path = dir.path().join("secret").display().to_string().replace('\\', "/");
        for source in [format!("@import \"{path}\";"), format!("@use \"{path}\";")] {
            assert!(compile_scss(&source).is_err(), "{source}");
        }
    }

    /// The manifest is checked: an id is required, slots are a closed list, and a pure theme may write the
    /// `[ui]` keys at the top level.
    #[test]
    fn the_manifest_is_validated() {
        let m = ThemeManifest::parse(
            "id = \"noite\"\nname = \"Noite\"\nversion = \"0.1.0\"\nkind = \"ui-theme\"\ncss = [\"a.css\"]\n\
             fonts = [\"fonts/Inter.ttf\"]\n[ui]\nextends = \"modern-l\"\nscss = [\"b.scss\"]\n",
        )
        .unwrap();
        assert_eq!((m.id.as_str(), m.name.as_str(), m.version.as_str()), ("noite", "Noite", "0.1.0"));
        assert_eq!(m.ui.extends.as_deref(), Some("modern-l"));
        assert_eq!(m.ui.css, ["a.css"]);
        assert_eq!(m.ui.scss, ["b.scss"]);
        assert_eq!(m.ui.fonts, ["fonts/Inter.ttf"]);
        assert!(ThemeManifest::parse("name = \"x\"").is_err());
        assert!(ThemeManifest::parse("id = \"../x\"").is_err());
        let bad_slot = ThemeManifest::parse("id = \"m\"\n[[ui.fragment]]\nslot = \"everywhere\"\nentry = \"a.html\"\n");
        assert!(bad_slot.unwrap_err().contains("unknown slot"));
    }

    /// A fragment's styles only apply inside the fragment, including rules inside `@media`.
    #[test]
    fn fragment_css_is_scoped() {
        let scoped = scope_css(
            ".grid, .tile:hover { gap: 6px; }\n@media (max-width: 900px) { .grid { gap: 2px; } }\n\
             @keyframes spin { from { opacity: 0; } to { opacity: 1; } }\n:scope { padding: 4px; }",
            "[data-av-fragment=\"m\"]",
        );
        assert!(scoped.contains("[data-av-fragment=\"m\"] .grid, [data-av-fragment=\"m\"] .tile:hover { gap: 6px; }"));
        assert!(scoped.contains("@media (max-width: 900px) { [data-av-fragment=\"m\"] .grid { gap: 2px; } }"));
        assert!(scoped.contains("@keyframes spin { from { opacity: 0; } to { opacity: 1; } }"));
        assert!(scoped.contains("[data-av-fragment=\"m\"] { padding: 4px; }"));
    }

    /// The default theme ships its own templates, icons, fonts and pictures, and every one of them loads.
    #[test]
    fn the_default_theme_loads_clean_with_its_own_files() {
        let set = ThemeSet::builtin(DEFAULT_THEME);
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.id(), DEFAULT_THEME);
        assert_eq!(set.layers.len(), 2);
        assert_eq!(set.fonts().len(), 3, "the Core's font and the two Barlow weights");
        assert!(set.fonts().iter().any(|font| font.name.contains("BarlowSemiCondensed-SemiBold")));
        assert!(set.icon("c-zones").is_some() && set.icon("pause").is_some());
        let (layer, _) = set.template("av-cx-key", usize::MAX).unwrap();
        assert_eq!(set.layers[layer].id, DEFAULT_THEME);
        let grain = set.assets().into_iter().find(|asset| asset.path == "tex/grain.png").expect("the grain picture");
        assert_eq!(&grain.bytes[1..4], b"PNG");
        assert_eq!(set.token("--av-ink").as_deref(), Some("#f1ecdf"));
        assert!(ThemeSet::builtin_themes().contains(&(DEFAULT_THEME, "Default")));
        assert!(ThemeSet::is_builtin(DEFAULT_THEME));
    }

    /// `console`, the default theme's older name, still opens the default theme, as a built-in theme and as what a
    /// folder extends, so the configurations and theme folders written for it keep working.
    #[test]
    fn console_is_the_older_name_of_the_default_theme() {
        let by_alias = ThemeSet::builtin(CONSOLE_ALIAS);
        assert_eq!(by_alias.errors, Vec::new());
        assert_eq!(by_alias.id(), DEFAULT_THEME);
        assert_eq!(by_alias.stylesheets(), ThemeSet::builtin(DEFAULT_THEME).stylesheets());
        assert!(ThemeSet::is_builtin(CONSOLE_ALIAS));
        assert_eq!((ThemeSet::builtin_id(CONSOLE_ALIAS), ThemeSet::builtin_id("noite")), (DEFAULT_THEME, "noite"));
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"old\"\n[ui]\nextends = \"console\"\n");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.layers.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), [CORE_ID, DEFAULT_THEME, "old"]);
    }

    /// The Console's folder is a ready layout mod: a player copies it, changes what they like and points the game
    /// at the copy. Loaded from the folder it must stand alone on the Core and give the same stylesheets (in the
    /// same order), templates, icons and pictures as the built-in theme, without errors.
    #[test]
    fn the_console_folder_loads_as_the_built_in_theme() {
        let root = Path::new("assets/themes/console");
        let folder = ThemeSet::load_dir(&root);
        let builtin = ThemeSet::builtin("console");
        assert!(folder.errors.is_empty(), "{:?}", folder.errors);
        assert_eq!(folder.layers.len(), builtin.layers.len(), "the Core and the Console, nothing else");
        let (from_dir, built_in) = (&folder.layers[1], &builtin.layers[1]);
        let sheet = |s: &StyleSheet| s.name.rsplit('/').next().unwrap_or_default().to_owned();
        assert_eq!(
            from_dir.styles.iter().map(sheet).collect::<Vec<_>>(),
            built_in.styles.iter().map(sheet).collect::<Vec<_>>()
        );
        let keys = |m: &HashMap<String, Template>| m.keys().cloned().collect::<Vec<_>>();
        let (mut a, mut b) = (keys(&from_dir.templates), keys(&built_in.templates));
        a.sort();
        b.sort();
        assert_eq!(a, b);
        assert_eq!(from_dir.icons.len(), built_in.icons.len());
        assert_eq!(from_dir.assets.len(), built_in.assets.len());
        assert_eq!(from_dir.data, built_in.data);
        assert_eq!(folder.token("--av-ink"), builtin.token("--av-ink"));
    }

    /// Every file of the Console's folder is built in: a file added to the folder but not to the list would be
    /// silently missing from the game.
    #[test]
    fn every_console_file_is_built_in() {
        let set = ThemeSet::builtin("console");
        let root = Path::new("assets/themes/console");
        let names = |sub: &str, ext: &str| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(root.join(sub))
                .unwrap()
                .flatten()
                .filter_map(|entry| entry.file_name().to_str()?.strip_suffix(ext).map(str::to_owned))
                .collect();
            names.sort();
            names
        };
        let layer = &set.layers[1];
        for name in names("templates", ".html") {
            assert!(layer.templates.contains_key(&name), "templates/{name}.html is not built in");
        }
        for name in names("icons", ".svg") {
            assert!(layer.icons.contains_key(&name), "icons/{name}.svg is not built in");
        }
        for name in names("", ".css") {
            assert!(
                layer.styles.iter().any(|s| s.name.ends_with(&format!("/{name}.css"))),
                "{name}.css is not built in"
            );
        }
        for name in names("tex", ".png") {
            assert!(layer.assets.contains_key(&format!("tex/{name}.png")), "tex/{name}.png is not built in");
        }
        for name in names("", ".toml").into_iter().filter(|n| n != "theme") {
            assert!(layer.data.contains_key(&format!("{name}.toml")), "{name}.toml is not built in");
        }
        for name in names("fonts", ".ttf") {
            assert!(
                layer.fonts.iter().any(|f| f.name.rsplit('/').next() == Some(&format!("{name}.ttf"))),
                "fonts/{name}.ttf is not built in"
            );
        }
    }

    /// A theme folder's data files (`minimap.toml`) are read over the theme it extends; one that does not parse is
    /// reported and the built-in one stays.
    #[test]
    fn a_theme_folder_overrides_data_files() {
        let set = ThemeSet::builtin("console");
        let builtin = set.data("minimap.toml").expect("the console's minimap.toml");
        let table = parse_data(builtin).expect("the console's minimap.toml parses");
        assert_eq!(table.get("style").and_then(DataValue::as_str), Some("calm"), "the built-in preset in use");
        assert!(table.get("calm").is_some(), "the built-in file defines the preset it names");
        assert_eq!(ThemeSet::builtin(FALLBACK_THEME).data("minimap.toml"), None);

        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"ink\"\n[ui]\nextends = \"console\"\n");
        write(dir.path(), "minimap.toml", "style = \"ink\"\n");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.data("minimap.toml"), Some("style = \"ink\"\n"));
        assert_eq!(set.data("theme.toml"), None, "the manifest is not a data file");
        let table = parse_data(set.data("minimap.toml").unwrap()).unwrap();
        assert_eq!(table.get("style").and_then(DataValue::as_str), Some("ink"));

        write(dir.path(), "minimap.toml", "style = ");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors.len(), 1);
        assert_eq!(set.errors[0].file, "minimap.toml");
        assert_eq!(set.data("minimap.toml"), Some(builtin));
    }

    /// A theme folder's pictures (`tex/`) are served by path, over the theme it extends.
    #[test]
    fn a_theme_folder_ships_pictures_over_its_base() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"warm\"\n[ui]\nextends = \"console\"\n");
        write(dir.path(), "tokens.css", ":root { --lamp: #ff9a3c; }");
        write(dir.path(), "tex/grain.png", "not really a png");
        write(dir.path(), "tex/notes.txt", "ignored: not a picture");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        assert_eq!(set.layers.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), [CORE_ID, DEFAULT_THEME, "warm"]);
        let assets = set.assets();
        assert_eq!(assets.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(), ["tex/grain.png"]);
        assert_eq!(assets[0].bytes.as_slice(), b"not really a png");
        assert_eq!(set.token("--lamp").as_deref(), Some("#ff9a3c"));
    }

    /// Tokens resolve through `var()` chains, so `<av-icon color="var(--av-accent)">` gets a real colour.
    #[test]
    fn tokens_follow_var_references() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "tokens.css",
            ":root { --av-brand: #123456; --av-accent: var(--av-brand); --x: var(--nope, red); }",
        );
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.token("--av-accent").as_deref(), Some("#123456"));
        assert_eq!(set.token("--x").as_deref(), Some("red"));
        assert_eq!(set.token("--missing"), None);
    }

    /// A problem prints as `source/file:line: message`, leaving out the parts it does not have.
    #[test]
    fn a_problem_prints_only_the_parts_it_has() {
        let e = |file: &str, line| UiError { source: "noite".into(), file: file.into(), line, message: "bad".into() };
        assert_eq!(e("", 0).to_string(), "noite: bad");
        assert_eq!(e("theme.css", 0).to_string(), "noite/theme.css: bad");
        assert_eq!(e("", 7).to_string(), "noite:7: bad");
        assert_eq!(e("a.html", 7).to_string(), "noite/a.html:7: bad");
    }

    /// A font or a picture prints its name and size, never its bytes, so a log of a theme set stays readable.
    #[test]
    fn binary_files_print_their_size_not_their_bytes() {
        let font = FontAsset { name: "a.ttf".into(), bytes: std::sync::Arc::new(vec![0; 3]) };
        assert_eq!(format!("{font:?}"), "FontAsset(a.ttf, 3 bytes)");
        let picture = ThemeAsset { path: "tex/g.png".into(), bytes: std::sync::Arc::new(vec![0; 1024]) };
        assert_eq!(format!("{picture:?}"), "ThemeAsset(tex/g.png, 1024 bytes)");
    }

    /// An unknown built-in theme gives the fallback one and says so; the Core alone is a theme too.
    #[test]
    fn an_unknown_built_in_theme_falls_back() {
        let set = ThemeSet::builtin("neon");
        assert_eq!(set.id(), FALLBACK_THEME);
        assert_eq!(set.errors.len(), 1);
        assert_eq!(set.errors[0].to_string(), format!("neon: no built-in theme \"neon\": using {FALLBACK_THEME}"));
        assert!(set.token("--av-ink").is_some(), "the fallback theme's tokens are there");
        let core = ThemeSet::builtin(CORE_ID);
        assert_eq!((core.id(), core.layers.len(), core.errors.len()), (CORE_ID, 1, 0));
        assert!(ThemeSet::is_builtin(CORE_ID) && ThemeSet::is_builtin(DEFAULT_THEME));
        assert!(!ThemeSet::is_builtin("neon"));
        assert_eq!(ThemeSet::builtin_themes()[0].0, FALLBACK_THEME);
        assert_eq!(ThemeSet::default().id(), CORE_ID, "an empty set answers with the Core's id");
    }

    /// A manifest that does not parse, has no id or a bad one is reported, and the folder still loads under its
    /// folder's name over the default base: its stylesheets still apply.
    #[test]
    fn a_broken_manifest_is_reported_and_the_folder_still_loads() {
        for manifest in ["id = ", "id = \"bad id\"", "id = 3", "[ui]\nextends = \"modern-l\"\n"] {
            let outer = tempfile::tempdir().unwrap();
            let dir = outer.path().join("my-theme");
            write(&dir, "theme.toml", manifest);
            write(&dir, "tokens.css", ":root { --lamp: #ff9a3c; }");
            let set = ThemeSet::load_dir(&dir);
            assert_eq!(set.errors.len(), 1, "{manifest:?}: {:?}", set.errors);
            assert_eq!((set.errors[0].source.as_str(), set.errors[0].file.as_str()), ("my-theme", "theme.toml"));
            assert_eq!(set.id(), "my-theme");
            assert_eq!(set.layers[1].id, DEFAULT_EXTENDS, "{manifest:?}: a broken manifest extends nothing");
            assert_eq!(set.token("--lamp").as_deref(), Some("#ff9a3c"));
        }
    }

    /// A mod's broken manifest is reported under its own file name, so the toast points at the file to fix.
    #[test]
    fn a_broken_mod_manifest_names_mod_toml() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "mod.toml", "id = \"zones\"\n[[ui.fragment]]\nslot = \"everywhere\"\nentry = \"a.html\"\n");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors.len(), 1, "{:?}", set.errors);
        assert_eq!(set.errors[0].file, "mod.toml");
        assert!(set.errors[0].message.contains("unknown slot"), "{:?}", set.errors);
    }

    /// A manifest may place fragments in any of the known slots; each needs an entry file.
    #[test]
    fn a_manifest_fragment_in_a_known_slot_is_kept() {
        let m = ThemeManifest::parse(
            "id = \"zones\"\n[[ui.fragment]]\nslot = \"panel\"\nentry = \"ui/a.html\"\n\
             [[ui.fragment]]\nslot = \"region-top\"\nentry = \"ui/b.html\"\n",
        )
        .unwrap();
        assert_eq!(m.ui.fragment.iter().map(|f| f.slot.as_str()).collect::<Vec<_>>(), ["panel", "region-top"]);
        assert!(ThemeManifest::parse("id = \"m\"\n[[ui.fragment]]\nslot = \"panel\"\n").is_err());
        assert!(ThemeManifest::parse("id = \"a.b_c-1\"").is_ok());
        assert!(ThemeManifest::parse("id = \"\"").is_err());
        assert!(ThemeManifest::parse("id = \"x\"\ncss = \"one.css\"").is_err(), "a list, not a word");
    }

    /// A mod's folder adds its fragments to their slots; a fragment's `<style>` is scoped to it and joins the
    /// `mod` layer, after every theme's styles. A mod keeps its files in `ui/`.
    #[test]
    fn a_mod_folder_adds_its_fragments_with_scoped_styles() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "mod.toml",
            "id = \"zones\"\n[[ui.fragment]]\nslot = \"panel\"\nentry = \"ui/zone.html\"\n\
             [[ui.fragment]]\nslot = \"toolbar\"\nentry = \"ui/plain.html\"\n",
        );
        write(
            dir.path(),
            "ui/zone.html",
            "<style>.grid { gap: 1px; }</style><div class=\"grid\">{{ mod.count }}</div>",
        );
        write(dir.path(), "ui/plain.html", "<b>plain</b>");
        write(dir.path(), "ui/tokens.css", ":root { --zones-ink: #abc; }");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors, Vec::new());
        let placed: Vec<(&str, &str)> = set.fragments.iter().map(|f| (f.mod_id.as_str(), f.slot.as_str())).collect();
        assert_eq!(placed, [("zones", "panel"), ("zones", "toolbar")]);
        assert_eq!(set.mod_styles.len(), 1, "a fragment without a style adds none");
        let style = &set.mod_styles[0];
        assert_eq!((style.layer.as_str(), style.name.as_str()), ("mod", "zones/panel"));
        assert!(style.css.starts_with("@layer mod {"), "{}", style.css);
        assert!(style.css.contains("[data-av-fragment=\"zones\"] .grid { gap: 1px; }"), "{}", style.css);
        assert_eq!(set.stylesheets().last(), Some(style));
        assert_eq!(set.token("--zones-ink").as_deref(), Some("#abc"));
    }

    /// A fragment whose file is missing, leaves the mod's folder or does not parse is reported with the entry's
    /// path (and the line only when there is one); the mod's other fragments still load.
    #[test]
    fn a_broken_fragment_is_reported_and_the_others_load() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "mod.toml",
            "id = \"zones\"\n\
             [[ui.fragment]]\nslot = \"panel\"\nentry = \"missing.html\"\n\
             [[ui.fragment]]\nslot = \"panel\"\nentry = \"../outside.html\"\n\
             [[ui.fragment]]\nslot = \"toast\"\nentry = \"broken.html\"\n\
             [[ui.fragment]]\nslot = \"overlay\"\nentry = \"good.html\"\n",
        );
        write(dir.path(), "broken.html", "<div>\n<span>\n</div>");
        write(dir.path(), "good.html", "<i>ok</i>");
        let set = ThemeSet::load_dir(dir.path());
        let reported: Vec<(&str, usize)> = set.errors.iter().map(|e| (e.file.as_str(), e.line)).collect();
        assert_eq!(reported, [("missing.html", 0), ("../outside.html", 0), ("broken.html", 3)], "{:?}", set.errors);
        assert!(set.errors.iter().all(|e| e.source == "zones"));
        assert!(set.errors[1].to_string().starts_with("zones/../outside.html: "), "{}", set.errors[1]);
        assert_eq!(set.fragments.len(), 1);
        assert_eq!(set.fragments[0].slot, "overlay");
    }

    /// A fragment for a slot no theme has is refused before it is parsed, and a fragment that does not parse is
    /// refused with its line.
    #[test]
    fn add_fragment_refuses_an_unknown_slot_and_a_broken_template() {
        let mut set = ThemeSet::core();
        let refused = set.add_fragment("m", "everywhere", "<b>x</b>").unwrap_err();
        assert_eq!((refused.source.as_str(), refused.line), ("m", 0));
        assert!(refused.message.starts_with("unknown slot \"everywhere\""), "{refused}");
        let refused = set.add_fragment("m", "panel", "<i>\n<b>").unwrap_err();
        assert_eq!(refused.line, 2, "{refused}");
        assert!(set.fragments.is_empty() && set.mod_styles.is_empty());
        set.add_fragment("m", "key-bar", "<b>x</b>").unwrap();
        assert_eq!(set.fragments.len(), 1);
    }

    /// An icon that is not text and a picture that cannot be read are reported and left out; files of other kinds
    /// in those folders are ignored, and fonts are found by their extension in any letter case.
    #[test]
    fn icons_pictures_and_fonts_that_fail_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"odd\"\n");
        write(dir.path(), "icons/good.svg", "<svg/>");
        std::fs::write(dir.path().join("icons/bad.svg"), [0xff, 0xfe, 0x00]).unwrap();
        write(dir.path(), "icons/readme.txt", "not an icon");
        std::fs::create_dir_all(dir.path().join("tex/folder.png")).unwrap();
        write(dir.path(), "tex/ok.webp", "webp");
        write(dir.path(), "fonts/Inter.TTF", "font");
        write(dir.path(), "fonts/notes.txt", "not a font");
        let set = ThemeSet::load_dir(dir.path());
        let files: Vec<&str> = set.errors.iter().map(|e| e.file.as_str()).collect();
        assert_eq!(files, ["icons/bad.svg", "tex/folder.png"], "{:?}", set.errors);
        assert!(set.errors[0].message.contains("not UTF-8"), "{:?}", set.errors);
        assert_eq!(set.icon("good"), Some("<svg/>"));
        assert_eq!(set.icon("bad"), None);
        assert_eq!(set.icon("readme"), None);
        let layer = set.layers.last().unwrap();
        assert_eq!(layer.assets.keys().map(String::as_str).collect::<Vec<_>>(), ["tex/ok.webp"]);
        assert_eq!(layer.fonts.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["fonts/Inter.TTF"]);
    }

    /// Fonts the manifest lists replace the search of `fonts/`; one that is missing is reported.
    #[test]
    fn a_listed_font_that_is_missing_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "theme.toml", "id = \"f\"\nfonts = [\"fonts/missing.ttf\", \"fonts/Real.otf\"]\n");
        write(dir.path(), "fonts/Real.otf", "otf");
        write(dir.path(), "fonts/Unlisted.ttf", "ttf");
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.errors.len(), 1, "{:?}", set.errors);
        assert_eq!(set.errors[0].file, "fonts/missing.ttf");
        let layer = set.layers.last().unwrap();
        assert_eq!(layer.fonts.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["fonts/Real.otf"]);
    }

    /// A Sass source over the size cap is refused before a compiler thread is started.
    #[test]
    fn an_oversized_sass_source_is_refused_before_compiling() {
        let source = format!(".a {{ b: c; }}{}", " ".repeat(MAX_THEME_TEXT_BYTES as usize));
        assert_eq!(compile_scss(&source), Err("the stylesheet is too large".to_owned()));
    }

    /// Inside a quoted string an escaped quote does not end the string: a comment marker or a brace in it is text,
    /// and the rules after it are still scoped.
    #[test]
    fn escaped_quotes_keep_strings_whole_when_scoping() {
        let scoped = scope_css(r#".a { content: "\"/*k*/"; } .b { x: y; }"#, "[f]");
        assert!(scoped.contains(r#"[f] .a { content: "\"/*k*/"; }"#), "{scoped}");
        assert!(scoped.contains("[f] .b { x: y; }"), "{scoped}");
        let scoped = scope_css(r".a { content: '\'}'; } .b { x: y; }", "[f]");
        assert!(scoped.contains(r"[f] .a { content: '\'}'; }"), "{scoped}");
        assert!(scoped.contains("[f] .b { x: y; }"), "{scoped}");
    }

    /// A block that never closes is dropped with everything after it, and so is an unclosed comment; at-rules
    /// nested deeper than a real stylesheet goes are dropped, and up to that depth their rules are scoped.
    #[test]
    fn unfinished_and_over_deep_blocks_are_dropped() {
        let scoped = scope_css(".a { x: y; } .b { x: y;", "[f]");
        assert!(scoped.contains("[f] .a { x: y; }") && !scoped.contains(".b"), "{scoped}");
        let nest = |depth: usize| format!("{}.x {{ y: z; }}{}", "@media a { ".repeat(depth), "}".repeat(depth));
        let kept = scope_css(&nest(MAX_CSS_NESTING), "[f]");
        assert!(kept.contains("[f] .x { y: z; }"), "{kept}");
        let deep = scope_css(&nest(MAX_CSS_NESTING + 1), "[f]");
        assert!(!deep.contains(".x"), "{deep}");
        assert_eq!(deep.matches("@media").count(), MAX_CSS_NESTING);
        let scoped = scope_css("/* never closed .a { x: y; }", "[f]");
        assert!(!scoped.contains(".a"), "{scoped}");
    }

    /// Statements outside blocks are copied, except `@import` in any letter case, which could load a file from
    /// outside the fragment.
    #[test]
    fn statements_are_kept_but_imports_are_dropped() {
        let scoped =
            scope_css("@charset \"utf-8\"; @IMPORT 'x.css'; @import url(y.css); .a { x: y; } @import 'z';", "[f]");
        assert!(scoped.contains("@charset \"utf-8\";"), "{scoped}");
        assert!(!scoped.to_ascii_lowercase().contains("@import"), "{scoped}");
        assert!(scoped.contains("[f] .a { x: y; }"), "{scoped}");
    }

    /// A token that points at a token nobody declares, with no fallback, has no value; a cycle of references stops
    /// instead of looping.
    #[test]
    fn a_dangling_token_has_no_value_and_a_cycle_ends() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "tokens.css",
            ":root { --a: var(--nope); --b: var(--a); --x: var(--y); --y: var(--x); --c: var(--nope, var(--b2)); \
             --b2: #fff; }",
        );
        let set = ThemeSet::load_dir(dir.path());
        assert_eq!(set.token("--a"), None);
        assert_eq!(set.token("--b"), None);
        assert_eq!(set.token("--c").as_deref(), Some("#fff"), "a fallback may itself be a reference");
        assert!(set.token("--x").is_none_or(|v| v.starts_with("var(")));
    }

    /// Lookups that find nothing answer `None`: a template below the bottom layer, an unknown icon or data file.
    #[test]
    fn lookups_that_find_nothing_are_none() {
        let set = ThemeSet::builtin("console");
        assert!(set.template("hud", 0).is_none(), "nothing is below the Core");
        assert_eq!(set.template("hud", 1).map(|(layer, _)| layer), Some(0));
        assert!(set.template("no-such-template", usize::MAX).is_none());
        assert_eq!(set.icon("no-such-icon"), None);
        assert_eq!(set.data("no-such.toml"), None);
        assert!(parse_data("a = ").is_err());
        assert_eq!(parse_data("a = 1").unwrap().get("a").and_then(DataValue::as_integer), Some(1));
    }

    /// Two layers with a picture at the same path give the top layer's, once.
    #[test]
    fn the_top_layers_picture_wins() {
        let mut set = ThemeSet::default();
        for (id, bytes) in [("base", b"old".to_vec()), ("top", b"new".to_vec())] {
            let mut layer = ThemeLayer { id: id.into(), ..ThemeLayer::default() };
            let asset = ThemeAsset { path: "tex/a.png".into(), bytes: std::sync::Arc::new(bytes) };
            layer.assets.insert(asset.path.clone(), asset);
            set.layers.push(layer);
        }
        let assets = set.assets();
        assert_eq!(assets.len(), 1);
        assert_eq!(assets[0].bytes.as_slice(), b"new");
    }

    /// A path with a NUL byte or a drive letter is refused before the disk is touched.
    #[test]
    fn nul_bytes_and_drive_letters_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.css", "x");
        assert_eq!(resolve_asset_path(dir.path(), "a\0.css"), Err("empty path".to_owned()));
        assert!(resolve_asset_path(dir.path(), "c:a.css").unwrap_err().contains("absolute"));
        assert!(resolve_asset_path(dir.path(), "./a.css").is_ok());
    }
}
