//! The Mods screen's model: what the screen shows and what each control does, on the [`Mods`] runtime.
//! No window here, so the whole behaviour is tested without av_win (`tests.rs`).

use std::collections::BTreeMap;

use av_mods::{Control, ModError, ModId, ModKind, ModStatus, Mods, Order, RunState, Widget, WorldView};
use avenue_mod_api::SettingValue;
use framework::cast::*;

/// How many mods one page of the list shows.
/// Five 44-pixel rows, the header and the footer fit the retail Graphic Options content area (~478 x 354).
pub const ROWS_PER_PAGE: usize = 5;

/// The most setting rows a settings page shows at once before it scrolls. This is the cap for the
/// generated panel; inside the retail frame the screen sets how many rows fit with
/// [`ScreenModel::set_visible_rows`]. Nine 34-pixel rows fit above the "Reset Defaults" / "Back to Mods"
/// row of the Graphic Options frame.
/// This value exists only in Avenue, not in the original game.
pub const SETTINGS_ROWS_MAX: usize = 9;

/// The page on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    /// The list of mods, from row `first`.
    List { first: usize },
    /// The settings page of one mod.
    Settings(ModId),
}

/// What a control of the screen does. Indexes are into the [`View`] the control was drawn from
/// (the screen is redrawn after each action, so they always match).
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// The "Enabled" checkbox of row `n` of [`View::rows`] (staged until Accept).
    ToggleMod(usize),
    /// The "Trusted" checkbox of row `n` (staged until Accept).
    ToggleTrust(usize),
    /// Accept: saves the staged choices (`Mods::set_enabled` / `set_trusted`) and closes.
    Accept,
    OpenSettings(usize),
    PrevPage,
    NextPage,
    /// Back from a settings page to the list.
    Back,
    /// Cancel (the dialog's Cancel button): closes and drops the staged choices.
    Close,
    /// Settings page: the checkbox of control `n`.
    Toggle(usize),
    /// Settings page: one step down (-1) or up (+1) of a number, or the previous / next option of a choice.
    Step(usize, i32),
    /// Settings page: the next option of a choice.
    Cycle(usize),
    /// Settings page: the text typed in the field of control `n`.
    SetText(usize, String),
    /// Settings page: the "Defaults" button.
    Defaults,
    /// The wheel, Up / Down, or the scroll bar's arrows move the settings page by `n` rows (positive: down),
    /// clamped to `0..=max_scroll`; the list goes to the next / previous page.
    /// This behaviour exists only in Avenue, not in the original game.
    Scroll(i32),
    /// Page Up / Page Down move the settings page by one screen of rows; the list moves by one page.
    /// This behaviour exists only in Avenue, not in the original game.
    ScrollPage(i32),
}

/// What the screen does after an action.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Draw the new view.
    Redraw,
    Close,
}

/// One mod in the list.
#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    pub id: ModId,
    /// The manifest's name.
    pub name: String,
    /// "v1.2.0".
    pub version: String,
    /// The short state tag of the headline: "Active", "Off", "Stopped", "Not loaded", "Failed".
    pub tag: String,
    /// "Native mod by A, B": the kind and the authors, shown when the mod has no description.
    pub byline: String,
    pub description: String,
    /// Why a mod that should run does not (or runs throttled); shown instead of the description.
    pub problem: Option<String>,
    /// The "On" checkbox: the staged choice, else the saved one.
    pub enabled: bool,
    /// The "Trust" checkbox: the staged choice, else the saved one.
    pub trusted: bool,
    pub has_settings: bool,
}

impl RowView {
    /// The first line of the row: "Name  v1.2.0  [Active]".
    pub fn headline(&self) -> String {
        format!("{}  {}  [{}]", self.name, self.version, self.tag)
    }

    /// The second line of the row: the problem, else the description, else the byline.
    pub fn detail(&self) -> &str {
        match &self.problem {
            Some(p) => p,
            None if self.description.trim().is_empty() => &self.byline,
            None => &self.description,
        }
    }
}

/// A package or item of the mods folder that did not load and has no row of its own (the list shows the mods the
/// game knows; this is what it refused before that: a package the mods profile leaves out, a manifest that does not
/// parse, a folder that is not a package, ...). It has no checkbox and no settings.
/// This exists only in Avenue, not in the original game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemView {
    /// The package's name when its manifest could be read, else the file, folder or mod the problem is about.
    pub name: String,
    /// "v1.2.0" when the manifest could be read, else empty.
    pub version: String,
    /// Why it did not load.
    pub reason: String,
}

impl ProblemView {
    /// The first line: "Name  v1.2.0  [Not loaded]".
    pub fn headline(&self) -> String {
        if self.version.is_empty() {
            format!("{}  [Not loaded]", self.name)
        } else {
            format!("{}  {}  [Not loaded]", self.name, self.version)
        }
    }
}

/// One control of a settings page.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingView {
    pub label: String,
    pub value: String,
    pub widget: Widget,
}

/// Everything the screen draws.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub title: String,
    /// The settings page: what an edit does (under the title). The list: the mods folder (in the footer).
    pub subtitle: String,
    pub rows: Vec<RowView>,
    /// The list: what did not load and has no row, each with its reason, after the rows (paged with them).
    pub problems: Vec<ProblemView>,
    pub settings: Vec<SettingView>,
    /// Settings page: the first setting row shown (the page scrolls when it has more rows than
    /// `visible_rows`); always in `0..=settings.len() - visible_rows`.
    pub scroll: usize,
    /// Settings page: how many setting rows the page shows at once.
    pub visible_rows: usize,
    pub has_prev: bool,
    pub has_next: bool,
    pub is_settings: bool,
    /// "Restart the game to apply the changes."
    pub restart_notice: bool,
    /// The answer to the last action (an error, or what changed).
    pub messages: Vec<String>,
    /// The list: one line that sums up the boot problems (each is listed in `problems`), if any.
    pub warning: Option<String>,
}

/// The headline tag of a mod's state, and the detail line when it should run and does not.
fn status_text(s: &ModStatus) -> (&'static str, Option<String>) {
    match s {
        ModStatus::Off => ("Off", None),
        ModStatus::Loaded(RunState::Running) => ("Active", None),
        ModStatus::Loaded(RunState::Throttled(n)) => {
            ("Active", Some(format!("Throttled: notices reach it one step in {n}.")))
        }
        ModStatus::Loaded(RunState::Disabled(why)) => ("Stopped", Some(format!("Switched off: {why}"))),
        ModStatus::Skipped(r) => ("Not loaded", Some(format!("Not loaded: {r}"))),
        ModStatus::Refused(r) => ("Not loaded", Some(format!("Not loaded: {r}"))),
        ModStatus::Failed(m) => ("Failed", Some(format!("Failed: {m}"))),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One line for the boot problems: how many folders were ignored and how many mods could not be read (each problem
/// also has its own line in the list, [`problem_lines`], without its full path; the full text goes to the log).
fn problems_summary(problems: &[ModError]) -> Option<String> {
    let ignored = problems.iter().filter(|p| matches!(p, ModError::NotAPackage { .. })).count();
    let other = problems.len() - ignored;
    let mut parts = Vec::new();
    if ignored > 0 {
        parts.push(format!("{} ignored in the mods folder", plural(ignored, "non-package item", "non-package items")));
    }
    if other > 0 {
        parts.push(format!("{} could not be loaded", plural(other, "mod", "mods")));
    }
    (!parts.is_empty()).then(|| parts.join("; ") + ".")
}

/// The subject and the reason of a boot problem, with the subject's own prefix taken off the reason; the id of the
/// mod it is about, when it names one that may have a row of its own.
fn problem_parts(problem: &ModError) -> (Option<&ModId>, String, String) {
    let text = problem.to_string();
    let reason = |prefix: &str| text.strip_prefix(&format!("{prefix}: ")).unwrap_or(&text).to_owned();
    let file = |path: &std::path::Path| {
        path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
    };
    match problem {
        ModError::Io { path, .. }
        | ModError::Package { path, .. }
        | ModError::Setting { path, .. }
        | ModError::Store { path, .. }
        | ModError::NotAPackage { path } => (None, file(path), reason(&path.display().to_string())),
        ModError::Manifest { origin, source } => (None, file(std::path::Path::new(origin)), source.to_string()),
        // The copy that is not kept has no row: the problem is its own line, named after the kept id.
        ModError::Duplicate { id, .. } => (None, id.to_string(), text.clone()),
        ModError::Wasm { id, .. }
        | ModError::Declaration { id, .. }
        | ModError::DependencyDown { id, .. }
        | ModError::Live { id, .. } => (Some(id), id.to_string(), reason(id.as_str())),
        ModError::NoUserFolder | ModError::UnknownMod(_) => (None, "Mods".to_owned(), text.clone()),
    }
}

/// One line for each thing that did not load and has no row in `rows`: first each package the mods profile left
/// out (with its manifest's name and version), then every other boot problem, in the order they were met. A problem
/// about a mod that has a row is shown on that row, not again here.
/// This exists only in Avenue, not in the original game. While the profile leaves a package out, this reads the
/// mods folder's manifests again ([`Mods::refused_packages`]); the screen asks for it only when it redraws.
fn problem_lines(mods: &Mods, rows: &[av_mods::ModRow]) -> Vec<ProblemView> {
    let refused = mods.refused_packages();
    let mut lines: Vec<ProblemView> = refused
        .iter()
        .map(|(manifest, why)| ProblemView {
            name: manifest.name.clone(),
            version: format!("v{}", manifest.version),
            reason: why.clone(),
        })
        .collect();
    for problem in mods.problems() {
        let (id, name, reason) = problem_parts(problem);
        let shown = id.is_some_and(|id| rows.iter().any(|r| r.id == *id) || refused.iter().any(|(m, _)| m.id == *id));
        if !shown {
            lines.push(ProblemView { name, version: String::new(), reason });
        }
    }
    lines
}

fn value_text(c: &Control) -> String {
    // A choice's value is the index of its option (what the mod's `settings_changed` gets); the page shows the text.
    if let (Widget::Dropdown { options }, SettingValue::Int(i)) = (&c.widget, &c.value)
        && let Some(option) = usize::try_from(*i).ok().and_then(|i| options.get(i))
    {
        return option.clone();
    }
    match &c.value {
        SettingValue::Bool(b) => if *b { "on" } else { "off" }.into(),
        SettingValue::Int(v) => v.to_string(),
        SettingValue::Float(v) => v.to_string(),
        SettingValue::Text(t) => t.clone(),
    }
}

/// `v` moved by `dir` steps of the control's widget, kept in its bounds and on its step grid; a choice moves to
/// the previous or next option, wrapping around (the settings page's `<` and `>` buttons).
pub fn stepped(c: &Control, dir: i32) -> Option<SettingValue> {
    let d = f64::from(dir.signum());
    match (&c.widget, &c.value) {
        (Widget::Dropdown { options }, SettingValue::Int(now)) => {
            let n = i64::try_from(options.len()).ok().filter(|n| *n > 0)?;
            Some(SettingValue::Int((now + i64::from(dir.signum())).rem_euclid(n)))
        }
        (Widget::Slider { min, max, step }, SettingValue::Int(v)) => {
            Some(SettingValue::Int((((*v).to_f64_lossy()) + d * step.max(1.0)).clamp(*min, *max).trunc_sat::<i64>()))
        }
        (Widget::Slider { min, max, step }, SettingValue::Float(v)) => {
            let n = ((v - min) / step).round() + d;
            Some(SettingValue::Float((min + n * step).clamp(*min, *max)))
        }
        _ => None,
    }
}

/// Stages `value` for `id`, or forgets the entry when it equals the saved choice.
fn stage(map: &mut BTreeMap<String, bool>, id: &str, value: bool, saved: bool) {
    if value == saved {
        map.remove(id);
    } else {
        map.insert(id.to_owned(), value);
    }
}

/// A checkbox cannot be staged without the user folder, since Accept could never save it. Unlike the original
/// game, the error is shown as the message instead, so the box never shows a choice that would be lost.
/// [`Mods::set_enabled`] and [`Mods::set_trusted`] fail with [`ModError::NoUserFolder`] in that case.
fn no_user_folder(mods: &Mods) -> Result<(), String> {
    if mods.paths().is_none() { Err(ModError::NoUserFolder.to_string()) } else { Ok(()) }
}

/// The screen's state.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenModel {
    pub page: Page,
    message: Option<String>,
    /// Checkboxes changed since the dialog opened and not accepted yet: mod ID -> value. Only values that
    /// differ from the saved choice are kept. Cancel drops them; Accept saves them.
    staged_enabled: BTreeMap<String, bool>,
    staged_trusted: BTreeMap<String, bool>,
    /// Settings page: the first row shown. Reset when a page opens; kept across edits so a click on a
    /// scrolled-to row does not jump back to the top.
    scroll: usize,
    /// Settings page: the rows that fit (set by the screen from its layout).
    visible_rows: usize,
}

impl Default for ScreenModel {
    fn default() -> Self {
        ScreenModel {
            page: Page::List { first: 0 },
            message: None,
            staged_enabled: BTreeMap::new(),
            staged_trusted: BTreeMap::new(),
            scroll: 0,
            visible_rows: SETTINGS_ROWS_MAX,
        }
    }
}

impl ScreenModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many setting rows the screen's layout fits (at least one); the scroll offset is clamped to it.
    pub fn set_visible_rows(&mut self, n: usize) {
        self.visible_rows = n.max(1);
    }

    /// The largest scroll offset for a page of `total` rows.
    fn max_scroll(&self, total: usize) -> usize {
        total.saturating_sub(self.visible_rows)
    }

    /// What to draw now.
    pub fn view(&self, mods: &Mods) -> View {
        let mut messages: Vec<String> = self.message.iter().cloned().collect();
        let restart_notice = mods.needs_restart() || !self.staged_enabled.is_empty() || !self.staged_trusted.is_empty();
        match &self.page {
            Page::List { first } => {
                let all = mods.rows();
                let rows = all
                    .iter()
                    .skip(*first)
                    .take(ROWS_PER_PAGE)
                    .map(|r| {
                        let kind = match r.kind {
                            ModKind::Content => "Content mod",
                            ModKind::Wasm => "Wasm mod",
                            ModKind::Native => "Native mod",
                        };
                        let by =
                            if r.authors.is_empty() { String::new() } else { format!(" by {}", r.authors.join(", ")) };
                        let (tag, problem) = status_text(&r.status);
                        RowView {
                            id: r.id.clone(),
                            name: r.name.clone(),
                            version: format!("v{}", r.version),
                            tag: tag.into(),
                            byline: format!("{kind}{by}"),
                            description: r.description.clone(),
                            problem,
                            enabled: self.staged_enabled.get(r.id.as_str()).copied().unwrap_or(r.enabled),
                            trusted: self.staged_trusted.get(r.id.as_str()).copied().unwrap_or(r.trusted),
                            has_settings: r.has_settings,
                        }
                    })
                    .collect();
                // The lines of what did not load follow the rows, on the same pages.
                let unloaded = problem_lines(mods, &all);
                let total = all.len() + unloaded.len();
                let rows_shown = all.len().saturating_sub(*first).min(ROWS_PER_PAGE);
                let problems = unloaded
                    .into_iter()
                    .skip(first.saturating_sub(all.len()))
                    .take(ROWS_PER_PAGE - rows_shown)
                    .collect();
                let folder = mods.paths().map(|p| p.mods_dir.display().to_string());
                View {
                    title: "Mods".into(),
                    subtitle: match folder {
                        Some(f) if all.is_empty() => format!("No mods found. Put mods in {f}"),
                        Some(f) => format!("Mods folder: {f}"),
                        None => "No user folder: mods are off".into(),
                    },
                    rows,
                    problems,
                    settings: Vec::new(),
                    scroll: 0,
                    visible_rows: self.visible_rows,
                    has_prev: *first > 0,
                    has_next: first + ROWS_PER_PAGE < total,
                    is_settings: false,
                    restart_notice,
                    messages,
                    warning: problems_summary(mods.problems()),
                }
            }
            Page::Settings(id) => {
                let (title, settings) = match mods.settings_page(id.as_str()) {
                    Ok(p) => (
                        p.title.clone(),
                        p.controls
                            .iter()
                            .map(|c| SettingView {
                                label: c.label.clone(),
                                value: value_text(c),
                                widget: c.widget.clone(),
                            })
                            .collect(),
                    ),
                    Err(e) => {
                        messages.push(e.to_string());
                        (id.to_string(), Vec::new())
                    }
                };
                let running = mods.rows().iter().any(|r| r.id == *id && matches!(r.status, ModStatus::Loaded(_)));
                View {
                    title: format!("{title} Settings"),
                    subtitle: if running {
                        "Changes apply immediately.".into()
                    } else {
                        "Changes are saved and apply when the mod is on.".into()
                    },
                    rows: Vec::new(),
                    problems: Vec::new(),
                    scroll: self.scroll.min(self.max_scroll(settings.len())),
                    visible_rows: self.visible_rows,
                    settings,
                    has_prev: false,
                    has_next: false,
                    is_settings: true,
                    restart_notice,
                    messages,
                    warning: None,
                }
            }
        }
    }

    /// Applies one action. Errors never escape: they become the message the next view shows. `world` and `out` go
    /// to `Mods::edit_setting`/`reset_settings` (the mod's `settings_changed` may queue commands; the caller applies
    /// them, as a site does).
    // `Action::SetText` carries a `String`, so the action cannot be `Copy`; every caller builds it for this one call.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "the action is matched inside a closure; callers pass it by value"
    )]
    pub fn apply(&mut self, mods: &mut Mods, world: &dyn WorldView, out: &mut Vec<Order>, action: Action) -> Outcome {
        self.message = None;
        let view = self.view(mods);
        let result: Result<Outcome, String> = (|| match action {
            Action::Close => {
                self.staged_enabled.clear();
                self.staged_trusted.clear();
                Ok(Outcome::Close)
            }
            Action::Accept => {
                for (id, on) in std::mem::take(&mut self.staged_trusted) {
                    mods.set_trusted(&id, on).map_err(|e: ModError| e.to_string())?;
                }
                for (id, on) in std::mem::take(&mut self.staged_enabled) {
                    mods.set_enabled(&id, on).map_err(|e: ModError| e.to_string())?;
                }
                Ok(Outcome::Close)
            }
            Action::Back => {
                self.page = Page::List { first: 0 };
                self.scroll = 0;
                Ok(Outcome::Redraw)
            }
            Action::Scroll(n) | Action::ScrollPage(n) => {
                let step = if matches!(action, Action::ScrollPage(_)) { self.visible_rows } else { 1 };
                if view.is_settings {
                    let rows = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX).saturating_mul(step);
                    let now = self.scroll.min(self.max_scroll(view.settings.len()));
                    let next = if n < 0 { now.saturating_sub(rows) } else { now.saturating_add(rows) };
                    self.scroll = next.min(self.max_scroll(view.settings.len()));
                } else if let Page::List { first } = &mut self.page {
                    if n > 0 && view.has_next {
                        *first += ROWS_PER_PAGE;
                    } else if n < 0 {
                        *first = first.saturating_sub(ROWS_PER_PAGE);
                    }
                }
                Ok(Outcome::Redraw)
            }
            Action::PrevPage | Action::NextPage => {
                if let Page::List { first } = &mut self.page {
                    *first = if action == Action::NextPage && view.has_next {
                        *first + ROWS_PER_PAGE
                    } else if action == Action::PrevPage {
                        first.saturating_sub(ROWS_PER_PAGE)
                    } else {
                        *first
                    };
                }
                Ok(Outcome::Redraw)
            }
            Action::ToggleMod(n) => {
                let row = view.rows.get(n).ok_or("no such mod")?;
                no_user_folder(mods)?;
                let saved = mods.rows().iter().find(|r| r.id == row.id).is_some_and(|r| r.enabled);
                stage(&mut self.staged_enabled, row.id.as_str(), !row.enabled, saved);
                Ok(Outcome::Redraw)
            }
            Action::ToggleTrust(n) => {
                let row = view.rows.get(n).ok_or("no such mod")?;
                no_user_folder(mods)?;
                let saved = mods.rows().iter().find(|r| r.id == row.id).is_some_and(|r| r.trusted);
                stage(&mut self.staged_trusted, row.id.as_str(), !row.trusted, saved);
                Ok(Outcome::Redraw)
            }
            Action::OpenSettings(n) => {
                let row = view.rows.get(n).ok_or("no such mod")?;
                self.page = Page::Settings(row.id.clone());
                self.scroll = 0;
                Ok(Outcome::Redraw)
            }
            Action::Toggle(_) | Action::Step(..) | Action::Cycle(_) | Action::SetText(..) | Action::Defaults => {
                let Page::Settings(id) = self.page.clone() else { return Err("not on a settings page".into()) };
                if action == Action::Defaults {
                    mods.reset_settings(world, id.as_str(), out).map_err(|e| e.to_string())?;
                    self.message = Some("Defaults restored.".into());
                    return Ok(Outcome::Redraw);
                }
                let page = mods.settings_page(id.as_str()).map_err(|e| e.to_string())?;
                let n = match &action {
                    Action::Toggle(n) | Action::Step(n, _) | Action::Cycle(n) | Action::SetText(n, _) => *n,
                    _ => unreachable!("matched above"),
                };
                let c = page.controls.get(n).ok_or("no such setting")?;
                let value = match (&action, &c.value, &c.widget) {
                    (Action::Toggle(_), SettingValue::Bool(b), _) => SettingValue::Bool(!b),
                    (Action::Step(_, d), _, _) => stepped(c, *d).ok_or("not a number or a choice")?,
                    (Action::Cycle(_), SettingValue::Int(now), Widget::Dropdown { options }) => {
                        let next = (usize::try_from(*now).unwrap_or(0) + 1) % options.len().max(1);
                        SettingValue::Int(i64::try_from(next).unwrap_or(0))
                    }
                    (Action::SetText(_, s), _, _) => SettingValue::Text(s.clone()),
                    _ => return Err(format!("{}: this control does not take that", c.label)),
                };
                mods.edit_setting(world, id.as_str(), &c.key, value, out).map_err(|e| e.to_string())?;
                Ok(Outcome::Redraw)
            }
        })();
        result.unwrap_or_else(|message| {
            self.message = Some(message);
            Outcome::Redraw
        })
    }
}
