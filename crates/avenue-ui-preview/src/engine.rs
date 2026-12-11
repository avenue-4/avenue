//! The engine: one UI session over the Blitz backend, the preview's state, and the frame.
//!
//! [`Engine`] owns everything one preview needs: the [`UiSession`] that renders the theme's templates into a Blitz
//! document, the [`PreviewCityState`] that plays the game's part, the mods of the Mods tab, the theme watcher, a
//! persistent [`UiLayer`] the backend repaints only where something changed, and the composited RGBA frame.
//!
//! Input goes the way it goes in the game's HUD window: a pointer event goes through [`UiSession::input`] to the
//! backend's own hit-test, the calls it returns are run by [`PreviewCityState::apply`], and an event the HUD does
//! not take is the city's ([`PreviewCityState::world_click`], [`PreviewCityState::game_key`]).
//!
//! Blitz is a pinned beta and a theme is user input, so every call into the session is guarded: a panic there
//! rebuilds the session from the last theme that drew, and is reported instead of ending the preview. Theme
//! problems (a Sass error, a broken template, a missing file) never stop anything: they are listed in
//! [`StateView::errors`], shown by the HUD as toasts, and marked on the frame by a red bar along its top edge.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;

use avenue_ui::{
    Disposition, PointerButton, QueryNode, Region, Size, ThemeSet, UiCall, UiInput, UiKey, UiLayer, UiSession,
};
use avenue_ui_blitz::BlitzBackend;
use serde_json::Value;

use crate::api::{
    ApiAction, ApiError, Button, CallLog, ChangeSource, ClickTarget, Command, EngineApi, EngineConfig, ErrorView,
    FrameRef, Hitbox, InputEvent, KeyPress, Locale, MAX_INPUT_EVENTS, MAX_SCALE, MAX_SIDE, MAX_TICK_SECONDS,
    MAX_TYPED_CHARS, Outcome, ReloadReport, Reply, STATE_LOG_LEN, SceneReport, SizeView, StateView, ThemeSource,
    ThemeView, WatchPoll,
};
use crate::frame;
use crate::mods::{ModCatalog, ModTheme, SampleMods, resolve_mod_theme};
use crate::scenes::{self, Step};
use crate::state::options::{FPS_SETTING, LAYOUT_SETTING, LAYOUTS};
use crate::state::{PreviewCityState, sim};

/// The most calls and problems kept for the server's next drain: a batch run never drains them.
const MAX_PENDING: usize = 256;

/// The step of time scenes and ticks are cut into, in seconds.
const STEP: f32 = 1.0 / 30.0;

/// How long after an input the engine still counts as busy (so a tooltip comes up on time), in seconds.
const BUSY_AFTER_INPUT: f32 = 1.0;

/// The height of the red bar that marks a frame drawn with theme problems, in logical pixels.
const ERROR_BAR: u32 = 6;

/// The colour of that bar.
const ERROR_RED: [u8; 3] = [220, 38, 38];

/// The message that tells Sass gave up for this process.
const SASS_OFF: &str = "Sass is switched off";

/// What an input routed through the HUD did.
#[derive(Default)]
struct Routed {
    disposition: Option<Disposition>,
    calls: Vec<CallLog>,
}

/// One running preview. Built and kept on one thread: the Blitz document is never sent across threads.
pub struct Engine {
    session: UiSession<BlitzBackend>,
    state: PreviewCityState,
    mods: Box<dyn ModCatalog + Send>,
    theme: ThemeSource,
    /// The last theme that drew without stopping the renderer: what a panic falls back to.
    last_good: ThemeSet,
    /// A theme just read, not yet proven by a paint.
    on_trial: Option<ThemeSet>,
    watcher: Option<Box<dyn ChangeSource>>,
    width: u32,
    height: u32,
    scale: u32,
    locale: Locale,
    night_default: bool,
    simulate_default: bool,
    scene: String,
    report: SceneReport,
    /// The HUD layer the backend paints into; kept so it repaints only what changed.
    layer: UiLayer,
    /// The backdrop of the current size and time of day, made once.
    backdrop: Option<((u32, u32, bool), Vec<u8>)>,
    rgba: Arc<[u8]>,
    version: u64,
    /// The last version handed to the server's loop.
    published: u64,
    /// Something outside the HUD layer changed (night, size, problems): the frame must be composited again.
    dirty: bool,
    reloads: u64,
    /// Problems that are not the theme's: a renderer that stopped, a watcher that gave up, a mod catalog that could
    /// not be read again.
    engine_errors: Vec<ErrorView>,
    log: VecDeque<CallLog>,
    fresh_log: VecDeque<CallLog>,
    fresh_errors: VecDeque<String>,
    /// Why the renderer stopped during the current command, if it did.
    stopped: Option<String>,
    since_input: f32,
    #[cfg(test)]
    panic_next: bool,
}

/// The theme a source stands for.
fn load_themes(source: &ThemeSource) -> Result<ThemeSet, String> {
    let read = |dir: &Path| -> Result<ThemeSet, String> {
        if !dir.is_dir() {
            return Err(format!("{}: not a folder", dir.display()));
        }
        catch_unwind(|| ThemeSet::load_dir(dir))
            .map_err(|panic| format!("{}: reading the theme stopped: {}", dir.display(), panic_text(&*panic)))
    };
    match source {
        ThemeSource::Builtin(id) if ThemeSet::is_builtin(id) => Ok(ThemeSet::builtin(id)),
        ThemeSource::Builtin(id) => {
            let known: Vec<&str> = ThemeSet::builtin_themes().into_iter().map(|(id, _)| id).collect();
            Err(format!("no built-in theme {id:?}; the built-in themes: {}", known.join(", ")))
        }
        ThemeSource::Dir(dir) => read(dir),
        ThemeSource::Mod(dir) => match resolve_mod_theme(dir)? {
            ModTheme::Dir(folder) => read(&folder),
            ModTheme::Builtin(id) => Ok(ThemeSet::builtin(&id)),
        },
    }
}

/// Checks a frame size against the command line's limits.
///
/// # Errors
/// A side of 0, a scale outside 1..=[`MAX_SCALE`], or a side over [`MAX_SIDE`] pixels once scaled.
pub fn check_size(width: u32, height: u32, scale: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("the width and the height must be above 0".to_owned());
    }
    if !(1..=MAX_SCALE).contains(&scale) {
        return Err(format!("the scale must be 1 to {MAX_SCALE}"));
    }
    for (name, side) in [("width", width), ("height", height)] {
        if side.checked_mul(scale).is_none_or(|pixels| pixels > MAX_SIDE) {
            return Err(format!("the {name} {side} at scale {scale} is over {MAX_SIDE} pixels"));
        }
    }
    Ok(())
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned())
}

fn new_session(themes: ThemeSet, width: u32, height: u32, scale: u32) -> UiSession<BlitzBackend> {
    let size = Size { width: width * scale, height: height * scale };
    #[allow(clippy::cast_precision_loss)]
    let factor = scale as f32;
    UiSession::new(BlitzBackend::new(size, factor), themes, size, factor)
}

/// A call's arguments as JSON: a list for a call of plain values, an object for a call of named ones.
fn call_args(call: &UiCall) -> Value {
    let inner = match serde_json::to_value(call) {
        Ok(Value::Object(map)) if map.len() == 1 => map.into_iter().next().map_or(Value::Null, |(_, v)| v),
        Ok(_) | Err(_) => Value::Null,
    };
    match inner {
        Value::Array(_) | Value::Object(_) => inner,
        Value::Null => Value::Array(Vec::new()),
        other => Value::Array(vec![other]),
    }
}

/// The HUD's input for a key the inspector sent: an editing key, Select All, or one typed character. `None` for a key
/// that is neither (a lone modifier, a function key, a shortcut).
#[must_use]
pub fn key_input(press: &KeyPress) -> Option<UiInput> {
    if (press.ctrl || press.meta) && press.key.eq_ignore_ascii_case("a") {
        return Some(UiInput::Key(UiKey::SelectAll));
    }
    let named = match press.key.as_str() {
        "Backspace" => Some(UiKey::Backspace),
        "Delete" => Some(UiKey::Delete),
        "ArrowLeft" => Some(UiKey::Left),
        "ArrowRight" => Some(UiKey::Right),
        "Home" => Some(UiKey::Home),
        "End" => Some(UiKey::End),
        "Escape" => Some(UiKey::Escape),
        "Enter" => Some(UiKey::Enter),
        _ => None,
    };
    if let Some(key) = named {
        return Some(UiInput::Key(key));
    }
    if press.ctrl || press.meta || press.alt {
        return None;
    }
    let mut chars = press.key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => Some(UiInput::Char(c)),
        _ => None,
    }
}

fn pointer_button(button: Button) -> PointerButton {
    match button {
        Button::Primary => PointerButton::Primary,
        Button::Secondary => PointerButton::Secondary,
        Button::Middle => PointerButton::Middle,
    }
}

fn disposition_name(disposition: Option<Disposition>) -> &'static str {
    match disposition {
        Some(Disposition::Consumed) => "ui",
        Some(Disposition::PassToGame) | None => "game",
    }
}

/// Paints the red bar that marks a frame drawn with theme problems.
fn error_bar(rgba: &mut [u8], width: u32, scale: u32) {
    let rows = (ERROR_BAR * scale) as usize;
    for pixel in rgba.chunks_exact_mut(4).take(rows * width as usize) {
        pixel[..3].copy_from_slice(&ERROR_RED);
    }
}

impl Engine {
    /// Starts a preview: reads the theme, shows the first scene.
    ///
    /// # Errors
    /// When the theme cannot be found, the size is over the limits, or the scene is unknown.
    pub fn new(config: EngineConfig) -> Result<Engine, String> {
        check_size(config.width, config.height, config.scale)?;
        let themes = load_themes(&config.theme)?;
        let mods = config.mods.unwrap_or_else(|| Box::new(SampleMods::new()));
        let session = new_session(themes.clone(), config.width, config.height, config.scale);
        let mut engine = Engine {
            session,
            state: PreviewCityState::sample(),
            mods,
            theme: config.theme,
            last_good: themes,
            on_trial: None,
            watcher: config.watcher,
            width: config.width,
            height: config.height,
            scale: config.scale,
            locale: config.locale,
            night_default: config.night,
            simulate_default: config.simulate,
            scene: String::new(),
            report: SceneReport::default(),
            layer: UiLayer::default(),
            backdrop: None,
            rgba: Arc::from(Vec::new()),
            version: 0,
            published: 0,
            dirty: true,
            reloads: 0,
            engine_errors: Vec::new(),
            log: VecDeque::new(),
            fresh_log: VecDeque::new(),
            fresh_errors: VecDeque::new(),
            stopped: None,
            since_input: BUSY_AFTER_INPUT,
            #[cfg(test)]
            panic_next: false,
        };
        engine.select_scene(&config.scene)?;
        Ok(engine)
    }

    /// The state the HUD shows and the game's hidden state behind it.
    #[must_use]
    pub fn state(&self) -> &PreviewCityState {
        &self.state
    }

    /// The name of the scene shown.
    #[must_use]
    pub fn scene(&self) -> &str {
        &self.scene
    }

    /// The elements matching a CSS selector, in logical pixels.
    pub fn query(&mut self, selector: &str) -> Vec<QueryNode> {
        self.guard(|session| session.query(selector)).unwrap_or_default()
    }

    /// Where each `<av-view>` ended up, in logical pixels.
    pub fn view_regions(&mut self) -> Vec<Region> {
        self.guard(UiSession::view_regions).unwrap_or_default()
    }

    /// Every problem known now: the theme's, the last render's, and the engine's own.
    #[must_use]
    pub fn errors(&self) -> Vec<ErrorView> {
        let theme = self.session.errors();
        theme.iter().map(ErrorView::from).chain(self.engine_errors.iter().cloned()).collect()
    }

    /// Shows a scene: the sample state with the mods at their defaults, changed by the scene's setup, then its steps
    /// played through the HUD. The HUD's own state (open windows, tabs) starts afresh.
    ///
    /// # Errors
    /// When no scene has that name or alias; the message lists them.
    pub fn select_scene(&mut self, name: &str) -> Result<(), String> {
        let scene = scenes::find(name).ok_or_else(|| format!("no scene {name:?}; the scenes: {}", scenes::names()))?;
        for entry in self.mods.entries(self.locale) {
            // A mod that cannot be reset keeps its values; the Mods tab shows them as they are.
            let _ = self.mods.reset(&entry.id);
        }
        let mut state = PreviewCityState::sample();
        state.world.night = self.night_default;
        state.world.sim.on = self.simulate_default;
        state.set_locale(self.locale, self.mods.as_ref());
        (scene.setup)(&mut state, self.mods.as_mut());
        self.state = state;
        scene.name.clone_into(&mut self.scene);
        self.rebuild_session(self.session.themes().clone());
        self.report = SceneReport { name: scene.name.to_owned(), ..SceneReport::default() };
        for step in scene.steps {
            match *step {
                Step::Click(selector) => match self.centre_of(selector) {
                    Some((x, y)) => {
                        let routed = self.press(x, y, PointerButton::Primary);
                        self.report.calls.extend(routed.calls);
                    }
                    None => self.report.unmatched.push(selector.to_owned()),
                },
                Step::Hover(selector) => match self.centre_of(selector) {
                    Some((x, y)) => {
                        self.route(&UiInput::PointerMove { x, y });
                    }
                    None => self.report.unmatched.push(selector.to_owned()),
                },
                Step::Type(text) => {
                    for c in text.chars() {
                        let routed = self.route(&UiInput::Char(c));
                        self.report.calls.extend(routed.calls);
                    }
                }
                Step::Wait(seconds) => self.pass_time(seconds),
            }
        }
        self.sync();
        Ok(())
    }

    /// The middle of the first element matching `selector`, in logical pixels.
    fn centre_of(&mut self, selector: &str) -> Option<(f32, f32)> {
        self.query(selector).first().map(|node| node.rect.center())
    }

    /// A fresh session with `themes` over the current state, at the current size.
    fn rebuild_session(&mut self, themes: ThemeSet) {
        let built = catch_unwind(AssertUnwindSafe(|| {
            let mut session = new_session(themes, self.width, self.height, self.scale);
            session.set_state(&self.state.snapshot);
            session
        }));
        match built {
            Ok(session) => self.session = session,
            Err(panic) => {
                let message = panic_text(&*panic);
                self.session = new_session(self.last_good.clone(), self.width, self.height, self.scale);
                self.session.set_state(&self.state.snapshot);
                self.renderer_stopped(&message);
            }
        }
        self.layer = UiLayer::default();
        self.dirty = true;
    }

    /// Runs `f` on the session; a panic there brings the last good theme back and is reported.
    fn guard<T>(&mut self, f: impl FnOnce(&mut UiSession<BlitzBackend>) -> T) -> Option<T> {
        #[cfg(test)]
        let forced = std::mem::take(&mut self.panic_next);
        let result = catch_unwind(AssertUnwindSafe(|| {
            #[cfg(test)]
            assert!(!forced, "a panic the test asked for");
            f(&mut self.session)
        }));
        match result {
            Ok(value) => Some(value),
            Err(panic) => {
                let message = panic_text(&*panic);
                self.on_trial = None;
                self.rebuild_session(self.last_good.clone());
                self.renderer_stopped(&message);
                None
            }
        }
    }

    fn renderer_stopped(&mut self, why: &str) {
        let message = format!("the renderer stopped on this theme ({why}); showing the last good one");
        self.engine_errors.retain(|e| e.source != "renderer");
        self.engine_errors.push(ErrorView {
            source: "renderer".to_owned(),
            file: String::new(),
            line: 0,
            message: message.clone(),
        });
        self.push_error(message.clone());
        self.stopped = Some(message);
        self.dirty = true;
    }

    fn push_error(&mut self, message: String) {
        if self.fresh_errors.len() >= MAX_PENDING {
            self.fresh_errors.pop_front();
        }
        self.fresh_errors.push_back(message);
    }

    /// Gives the session the state as it is now; it renders only what changed.
    fn sync(&mut self) {
        let snapshot = self.state.snapshot.clone();
        self.guard(|session| {
            session.set_state(&snapshot);
        });
    }

    /// Runs one call of the HUD the way the game would, and logs it.
    fn run_call(&mut self, call: &UiCall) -> CallLog {
        let applied = self.state.apply(call, self.mods.as_mut());
        if let Some(id) = &applied.reload_builtin {
            self.theme = ThemeSource::Builtin(id.clone());
            self.reload();
        }
        let entry = CallLog {
            name: call.name().to_owned(),
            args: call_args(call),
            wired: applied.wired,
            effect: applied.effect,
        };
        if self.log.len() >= STATE_LOG_LEN {
            self.log.pop_front();
        }
        self.log.push_back(entry.clone());
        if self.fresh_log.len() >= MAX_PENDING {
            self.fresh_log.pop_front();
        }
        self.fresh_log.push_back(entry.clone());
        entry
    }

    /// Routes one input event (logical pixels) through the HUD, runs the calls it made, and hands what the HUD did
    /// not take to the city.
    fn route(&mut self, input: &UiInput) -> Routed {
        self.since_input = 0.0;
        let Some((disposition, calls)) = self.guard(|session| session.input(input)) else {
            return Routed::default();
        };
        let mut routed = Routed { disposition: Some(disposition), calls: Vec::new() };
        for call in &calls {
            routed.calls.push(self.run_call(call));
        }
        if disposition == Disposition::PassToGame {
            match *input {
                UiInput::PointerUp { x, y, button: PointerButton::Primary } => {
                    self.state.world_click(x, y);
                }
                UiInput::Char(_) | UiInput::Key(_) => {
                    if let Some(call) = self.state.game_key(input) {
                        routed.calls.push(self.run_call(&call));
                    }
                }
                _ => {}
            }
        }
        self.sync();
        routed
    }

    /// A press and release at a point (logical pixels), as the pointer would make it.
    fn press(&mut self, x: f32, y: f32, button: PointerButton) -> Routed {
        let mut all = Routed::default();
        for input in
            [UiInput::PointerMove { x, y }, UiInput::PointerDown { x, y, button }, UiInput::PointerUp { x, y, button }]
        {
            let routed = self.route(&input);
            all.disposition = routed.disposition.or(all.disposition);
            all.calls.extend(routed.calls);
        }
        all
    }

    /// Lets `seconds` pass in steps of 1/30 s.
    fn pass_time(&mut self, seconds: f32) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let steps = (seconds.clamp(0.0, MAX_TICK_SECONDS) / STEP).round() as u32;
        for _ in 0..steps {
            self.step(STEP);
        }
    }

    /// Reads the theme again and gives it to the session, which keeps its own state (open windows, tabs, typed text).
    fn reload(&mut self) -> ReloadReport {
        self.reloads += 1;
        self.engine_errors.retain(|e| e.source != "renderer" && e.source != "theme" && e.source != "mods");
        let problems = self.mods.reload();
        for message in problems {
            self.engine_errors.push(ErrorView { source: "mods".to_owned(), message, ..ErrorView::default() });
        }
        self.state.refresh_mods(self.mods.as_ref());
        match load_themes(&self.theme) {
            Ok(themes) => {
                let trial = themes.clone();
                if self.guard(|session| session.reload(themes)).is_some() {
                    self.on_trial = Some(trial);
                }
            }
            Err(message) => {
                self.engine_errors.push(ErrorView { source: "theme".to_owned(), message, ..ErrorView::default() });
            }
        }
        self.sync();
        for _ in 0..10 {
            self.guard(|session| session.tick(STEP));
        }
        self.dirty = true;
        self.reload_report()
    }

    fn reload_report(&self) -> ReloadReport {
        let errors = self.errors();
        let sass_disabled = errors.iter().any(|e| e.message.contains(SASS_OFF));
        ReloadReport { reloads: self.reloads, errors, sass_disabled }
    }

    /// Paints the HUD and composites the frame when something changed; true when the frame is new.
    fn repaint_now(&mut self) -> bool {
        let Some(painted) = self.guard_paint() else { return false };
        if !(painted || self.dirty) || self.layer.pixels.is_empty() {
            return false;
        }
        if let Some(trial) = self.on_trial.take() {
            self.last_good = trial;
        }
        let regions = self.view_regions();
        let (width, height, night) = (self.layer.width, self.layer.height, self.state.world.night);
        let key = (width, height, night);
        let mut rgba = match &self.backdrop {
            Some((made, pixels)) if *made == key => pixels.clone(),
            _ => {
                let pixels = frame::backdrop(width, height, night);
                self.backdrop = Some((key, pixels.clone()));
                pixels
            }
        };
        #[allow(clippy::cast_precision_loss)]
        frame::stand_ins(&mut rgba, width, &regions, self.scale as f32, night);
        frame::over(&mut rgba, &self.layer);
        if !self.errors().is_empty() {
            error_bar(&mut rgba, width, self.scale);
        }
        self.rgba = Arc::from(rgba);
        self.version += 1;
        self.dirty = false;
        true
    }

    /// Paints the session into the persistent layer, guarded.
    fn guard_paint(&mut self) -> Option<bool> {
        let mut layer = std::mem::take(&mut self.layer);
        let painted = self.guard(|session| session.paint(&mut layer));
        if painted.is_some() {
            self.layer = layer;
        }
        painted
    }

    fn frame_ref(&self) -> FrameRef {
        FrameRef {
            version: self.version,
            width: self.layer.width,
            height: self.layer.height,
            rgba: Arc::clone(&self.rgba),
        }
    }

    fn size_view(&self) -> SizeView {
        SizeView {
            width: self.width,
            height: self.height,
            scale: self.scale,
            pixel_width: self.width * self.scale,
            pixel_height: self.height * self.scale,
        }
    }

    fn theme_view(&self) -> ThemeView {
        let (source, folder) = match &self.theme {
            ThemeSource::Builtin(_) => ("builtin", String::new()),
            ThemeSource::Dir(dir) => ("dir", folder_name(dir)),
            ThemeSource::Mod(dir) => ("mod", folder_name(dir)),
        };
        ThemeView {
            id: self.session.themes().id().to_owned(),
            source: source.to_owned(),
            folder,
            watched: self.watcher.is_some(),
        }
    }

    fn view(&self) -> StateView {
        let errors = self.errors();
        StateView {
            version: self.version,
            reloads: self.reloads,
            scene: self.scene.clone(),
            theme: self.theme_view(),
            size: self.size_view(),
            locale: self.locale,
            night: self.state.world.night,
            simulate: self.state.world.sim.on,
            sass_disabled: errors.iter().any(|e| e.message.contains(SASS_OFF)),
            snapshot: self.state.snapshot.clone(),
            local: None,
            errors,
            log: self.log.iter().cloned().collect(),
        }
    }

    fn hitboxes(&mut self) -> Vec<Hitbox> {
        #[allow(clippy::cast_precision_loss)]
        let scale = self.scale as f32;
        self.query("[data-av-on-click],[data-av-on-wheel],[data-field]")
            .into_iter()
            .map(|node| Hitbox {
                tag: node.tag,
                id: node.id,
                class: node.class,
                text: node.text,
                rect: [node.rect.x * scale, node.rect.y * scale, node.rect.width * scale, node.rect.height * scale],
                actions: node.actions,
            })
            .collect()
    }

    /// A pointer event in physical pixels, as the HUD's input in logical pixels.
    fn pointer_input(&self, event: InputEvent) -> Result<UiInput, ApiError> {
        #[allow(clippy::cast_precision_loss)]
        let scale = self.scale as f32;
        let at = |x: f32, y: f32| -> Result<(f32, f32), ApiError> {
            if x.is_finite() && y.is_finite() {
                Ok((x / scale, y / scale))
            } else {
                Err(ApiError::bad_request("the position must be a finite number"))
            }
        };
        Ok(match event {
            InputEvent::Move { x, y } => {
                let (x, y) = at(x, y)?;
                UiInput::PointerMove { x, y }
            }
            InputEvent::Down { x, y, button } => {
                let (x, y) = at(x, y)?;
                UiInput::PointerDown { x, y, button: pointer_button(button) }
            }
            InputEvent::Up { x, y, button } => {
                let (x, y) = at(x, y)?;
                UiInput::PointerUp { x, y, button: pointer_button(button) }
            }
            InputEvent::Leave => UiInput::PointerLeave,
            InputEvent::Wheel { x, y, dx, dy } => {
                let (x, y) = at(x, y)?;
                let (dx, dy) = at(dx, dy)?;
                UiInput::Wheel { x, y, dx, dy }
            }
            InputEvent::Pan { x, y, dx, dy } => {
                let (x, y) = at(x, y)?;
                let (dx, dy) = at(dx, dy)?;
                UiInput::Pan { x, y, dx, dy }
            }
            InputEvent::Pinch { x, y, scale: factor } => {
                let (x, y) = at(x, y)?;
                if !factor.is_finite() {
                    return Err(ApiError::bad_request("the pinch factor must be a finite number"));
                }
                UiInput::Pinch { x, y, scale: factor }
            }
        })
    }

    fn outcome(&mut self, routed: Routed) -> Outcome {
        self.repaint_now();
        Outcome { disposition: disposition_name(routed.disposition), calls: routed.calls, version: self.version }
    }

    fn input(&mut self, events: Vec<InputEvent>) -> Result<Outcome, ApiError> {
        if events.is_empty() || events.len() > MAX_INPUT_EVENTS {
            return Err(ApiError::bad_request(format!("send 1 to {MAX_INPUT_EVENTS} input events at once")));
        }
        let inputs = events.into_iter().map(|event| self.pointer_input(event)).collect::<Result<Vec<_>, _>>()?;
        let mut all = Routed::default();
        for input in &inputs {
            let routed = self.route(input);
            all.disposition = routed.disposition.or(all.disposition);
            all.calls.extend(routed.calls);
        }
        Ok(self.outcome(all))
    }

    fn click(&mut self, target: ClickTarget) -> Result<Outcome, ApiError> {
        let routed = match target {
            ClickTarget::Selector { selector } => {
                let (x, y) = self
                    .centre_of(&selector)
                    .ok_or_else(|| ApiError::not_found(format!("nothing matches {selector}")))?;
                self.press(x, y, PointerButton::Primary)
            }
            ClickTarget::Point { x, y, button } => {
                let UiInput::PointerDown { x, y, button } = self.pointer_input(InputEvent::Down { x, y, button })?
                else {
                    unreachable!("a press is a press");
                };
                self.press(x, y, button)
            }
        };
        Ok(self.outcome(routed))
    }

    fn key(&mut self, press: &KeyPress) -> Outcome {
        let routed = key_input(press).map(|input| self.route(&input)).unwrap_or_default();
        self.outcome(routed)
    }

    fn type_text(&mut self, text: &str) -> Result<Outcome, ApiError> {
        if text.chars().count() > MAX_TYPED_CHARS {
            return Err(ApiError::bad_request(format!("at most {MAX_TYPED_CHARS} characters can be typed at once")));
        }
        let mut all = Routed::default();
        for c in text.chars() {
            let routed = self.route(&UiInput::Char(c));
            all.disposition = routed.disposition.or(all.disposition);
            all.calls.extend(routed.calls);
        }
        Ok(self.outcome(all))
    }

    /// Runs a call given by name, refused exactly as a template's would be.
    fn call_by_name(&mut self, name: &str, args: &[Value]) -> Result<Routed, ApiError> {
        let call = UiCall::parse(name, args).map_err(|e| ApiError::bad_request(e.to_string()))?;
        Ok(Routed { disposition: Some(Disposition::Consumed), calls: vec![self.run_call(&call)] })
    }

    fn action(&mut self, action: ApiAction) -> Result<Outcome, ApiError> {
        let mut routed = Routed { disposition: Some(Disposition::Consumed), calls: Vec::new() };
        match action {
            ApiAction::Scene { name } => self.select_scene(&name).map_err(ApiError::bad_request)?,
            ApiAction::Lang { value } => {
                self.locale = value;
                self.state.set_locale(value, self.mods.as_ref());
            }
            ApiAction::Resize { width, height, scale } => {
                check_size(width, height, scale).map_err(ApiError::bad_request)?;
                (self.width, self.height, self.scale) = (width, height, scale);
                let size = Size { width: width * scale, height: height * scale };
                #[allow(clippy::cast_precision_loss)]
                let factor = scale as f32;
                self.guard(|session| session.resize(size, factor));
                self.layer = UiLayer::default();
                self.dirty = true;
            }
            ApiAction::Call { name, args } => routed = self.call_by_name(&name, &args)?,
            ApiAction::Funds { balance } => self.state.snapshot.funds.balance = balance,
            ApiAction::Population { value } => self.state.snapshot.city.population = value,
            ApiAction::Rci { r, c, i } => {
                if ![r, c, i].iter().all(|v| v.is_finite()) {
                    return Err(ApiError::bad_request("the demand must be finite numbers"));
                }
                let rci = &mut self.state.snapshot.rci;
                (rci.residential, rci.commercial, rci.industrial) =
                    (r.clamp(-1.0, 1.0), c.clamp(-1.0, 1.0), i.clamp(-1.0, 1.0));
            }
            ApiAction::Date { year, month } => {
                if !(1..=12).contains(&month) {
                    return Err(ApiError::bad_request("the month must be 1 to 12"));
                }
                sim::set_date(&mut self.state, year, month);
            }
            ApiAction::Speed { value } => {
                routed = self.call_by_name("sim.setSpeed", &[Value::from(value)])?;
            }
            ApiAction::Night { on } => {
                self.state.world.night = on;
                self.dirty = true;
            }
            ApiAction::Simulate { on } => self.state.world.sim.on = on,
            ApiAction::ShowFps { on } => {
                let call = UiCall::SettingsSet { id: FPS_SETTING.to_owned(), value: Value::Bool(on) };
                routed.calls.push(self.run_call(&call));
            }
            ApiAction::Layout { value } => {
                if !LAYOUTS.contains(&value.as_str()) {
                    return Err(ApiError::bad_request(format!("the layout is one of {}", LAYOUTS.join(", "))));
                }
                let call = UiCall::SettingsSet { id: LAYOUT_SETTING.to_owned(), value: Value::String(value) };
                routed.calls.push(self.run_call(&call));
            }
            ApiAction::Tick { seconds } => {
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err(ApiError::bad_request("the seconds must be a number of 0 or more"));
                }
                self.pass_time(seconds.min(MAX_TICK_SECONDS));
            }
            ApiAction::LargeCity { available } => self.state.set_large_city(available),
            ApiAction::FailNextJob { on } => self.state.world.fail_next = on,
            ApiAction::Reload => {
                self.reload();
            }
        }
        self.sync();
        Ok(self.outcome(routed))
    }

    /// Makes the next guarded session call panic, to test the recovery.
    #[cfg(test)]
    fn inject_panic_once(&mut self) {
        self.panic_next = true;
    }
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

impl EngineApi for Engine {
    fn handle(&mut self, command: Command) -> Reply {
        self.stopped = None;
        let reply = match command {
            Command::State => Reply::State(Box::new(self.view())),
            Command::Hitboxes => Reply::Hitboxes(self.hitboxes()),
            Command::Scenes => Reply::Scenes(scenes::infos()),
            Command::Frame => Reply::Frame(self.frame()),
            Command::Input(events) => self.input(events).map_or_else(Reply::Error, Reply::Outcome),
            Command::Click(target) => self.click(target).map_or_else(Reply::Error, Reply::Outcome),
            Command::Key(press) => Reply::Outcome(self.key(&press)),
            Command::Type(text) => self.type_text(&text).map_or_else(Reply::Error, Reply::Outcome),
            Command::Action(action) => self.action(action).map_or_else(Reply::Error, Reply::Outcome),
            Command::Shutdown => {
                Reply::Outcome(Outcome { disposition: "ui", calls: Vec::new(), version: self.version })
            }
        };
        match self.stopped.take() {
            Some(message) => Reply::Error(ApiError::internal(message)),
            None => reply,
        }
    }

    fn step(&mut self, dt: f32) -> bool {
        let dt = dt.max(0.0);
        let moving = self.guard(|session| session.tick(dt)).unwrap_or(false);
        let changed = self.state.advance(dt);
        if changed {
            self.sync();
        }
        self.since_input += dt;
        let world = &self.state.world;
        let running = world.sim.on && self.state.snapshot.speed > 0;
        let jobs = world.mega.running() || world.restore.running() || world.compat.running();
        moving || changed || running || jobs || !world.toasts.is_empty() || self.since_input < BUSY_AFTER_INPUT
    }

    fn poll_watch(&mut self) -> Option<ReloadReport> {
        let poll = self.watcher.as_mut()?.poll();
        match poll {
            WatchPoll::Quiet => None,
            WatchPoll::Changed => Some(self.reload()),
            WatchPoll::Failed(message) => {
                self.engine_errors.push(ErrorView {
                    source: "watcher".to_owned(),
                    message: message.clone(),
                    ..ErrorView::default()
                });
                self.push_error(message);
                self.dirty = true;
                Some(self.reload_report())
            }
        }
    }

    fn repaint(&mut self) -> Option<FrameRef> {
        self.repaint_now();
        (self.version > self.published).then(|| {
            self.published = self.version;
            self.frame_ref()
        })
    }

    fn frame(&mut self) -> FrameRef {
        self.repaint_now();
        self.frame_ref()
    }

    fn drain_log(&mut self) -> Vec<CallLog> {
        self.fresh_log.drain(..).collect()
    }

    fn drain_errors(&mut self) -> Vec<String> {
        self.fresh_errors.drain(..).collect()
    }

    fn scene_report(&self) -> SceneReport {
        SceneReport { errors: self.errors(), ..self.report.clone() }
    }

    /// Lets the theme's transitions come to rest without moving the game's time: a scene caught while a job runs
    /// (a conversion, a restore, a backup) is drawn while it runs.
    fn settle(&mut self) {
        for _ in 0..30 {
            self.guard(|session| session.tick(STEP));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        Engine::new(EngineConfig { width: 800, height: 600, ..EngineConfig::default() }).expect("it starts")
    }

    /// The inspector's key names become the HUD's editing keys or typed characters; shortcuts and lone modifiers are
    /// nothing.
    #[test]
    fn keys_map_to_the_huds_input() {
        let press = |key: &str| KeyPress { key: key.into(), ..KeyPress::default() };
        assert_eq!(key_input(&press("Enter")), Some(UiInput::Key(UiKey::Enter)));
        assert_eq!(key_input(&press("ArrowLeft")), Some(UiInput::Key(UiKey::Left)));
        assert_eq!(key_input(&press("Backspace")), Some(UiInput::Key(UiKey::Backspace)));
        assert_eq!(key_input(&press("Escape")), Some(UiInput::Key(UiKey::Escape)));
        assert_eq!(key_input(&press("7")), Some(UiInput::Char('7')));
        assert_eq!(key_input(&press("é")), Some(UiInput::Char('é')));
        assert_eq!(key_input(&KeyPress { meta: true, ..press("a") }), Some(UiInput::Key(UiKey::SelectAll)));
        assert_eq!(key_input(&KeyPress { ctrl: true, ..press("c") }), None);
        assert_eq!(key_input(&press("Shift")), None);
        assert_eq!(key_input(&press("F5")), None);
    }

    /// A call's arguments as the log shows them.
    #[test]
    fn call_arguments_are_json() {
        assert_eq!(call_args(&UiCall::SimSetSpeed(3)), serde_json::json!([3]));
        assert_eq!(call_args(&UiCall::ToolCancel), serde_json::json!([]));
        let tool = call_args(&UiCall::ToolSelect { kind: "zone".into(), id: "r".into() });
        assert_eq!(tool, serde_json::json!({ "kind": "zone", "id": "r" }));
    }

    /// The size limits of the command line hold for the engine too.
    #[test]
    fn sizes_are_checked() {
        assert!(check_size(1440, 900, 1).is_ok());
        assert!(check_size(4096, 2048, 2).is_ok());
        assert!(check_size(0, 900, 1).is_err());
        assert!(check_size(4097, 900, 2).is_err());
        assert!(check_size(800, 600, 0).is_err());
        assert!(check_size(800, 600, MAX_SCALE + 1).is_err());
        assert!(check_size(u32::MAX, 600, 4).is_err(), "no overflow");
        assert!(Engine::new(EngineConfig { width: 9000, ..EngineConfig::default() }).is_err());
    }

    /// A panic inside the renderer is answered as an error, listed, and the next frame is drawn from the last good
    /// theme with the state kept.
    #[test]
    fn panic_in_render_keeps_the_last_good_theme() {
        let mut engine = engine();
        engine.handle(Command::Action(ApiAction::Speed { value: 2 }));
        let before = engine.frame();
        engine.inject_panic_once();
        let reply = engine.handle(Command::Click(ClickTarget::Selector { selector: "[data-speed=\"1\"]".into() }));
        assert!(matches!(reply, Reply::Error(ref e) if e.status == 500 && e.error.contains("renderer")), "{reply:?}");
        assert!(engine.errors().iter().any(|e| e.source == "renderer"));
        assert!(engine.drain_errors().iter().any(|m| m.contains("last good")));
        let after = engine.frame();
        assert!(after.version > before.version, "a frame is drawn again");
        assert_eq!(after.rgba.len(), 800 * 600 * 4);
        assert_eq!(engine.state().snapshot.speed, 2, "the state is kept");
        let Reply::Outcome(done) =
            engine.handle(Command::Click(ClickTarget::Selector { selector: "[data-speed=\"1\"]".into() }))
        else {
            panic!("the HUD answers again");
        };
        assert_eq!(done.calls[0].name, "sim.setSpeed");
        assert_eq!(engine.state().snapshot.speed, 1);
    }

    /// The server's loop gets each new frame once, also when a command already painted it; the log and the errors
    /// are drained once.
    #[test]
    fn repaint_hands_each_frame_over_once() {
        let mut engine = engine();
        assert!(engine.repaint().is_some(), "the first frame");
        assert!(engine.repaint().is_none(), "nothing new");
        engine.handle(Command::Action(ApiAction::Night { on: true }));
        let frame = engine.repaint().expect("the night frame, painted by the command");
        assert_eq!(frame.version, engine.frame().version);
        assert!(engine.repaint().is_none());
        engine.handle(Command::Action(ApiAction::Speed { value: 3 }));
        assert_eq!(engine.drain_log().len(), 1);
        assert!(engine.drain_log().is_empty());
    }

    /// A theme problem marks the frame with a red bar along its top edge; a good theme draws none.
    #[test]
    fn theme_problems_mark_the_frame() {
        let mut good = engine();
        let frame = good.frame();
        assert_ne!(&frame.rgba[..3], &ERROR_RED, "no bar");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("theme.toml"), "id = \"x\"\nextends = \"default\"\ncss = [\"bad.scss\"]\n")
            .unwrap();
        std::fs::write(dir.path().join("bad.scss"), ".a { color: ; }}}").unwrap();
        let mut broken = Engine::new(EngineConfig {
            theme: ThemeSource::Dir(dir.path().to_path_buf()),
            width: 800,
            height: 600,
            ..EngineConfig::default()
        })
        .unwrap();
        assert!(broken.errors().iter().any(|e| e.file == "bad.scss"));
        let frame = broken.frame();
        assert_eq!(&frame.rgba[..3], &ERROR_RED);
        let below = (ERROR_BAR as usize * 800 + 400) * 4;
        assert_ne!(&frame.rgba[below..below + 3], &ERROR_RED, "only a bar");
    }

    /// A scene starts from the mods' defaults and the sample state, whatever the previous one changed.
    #[test]
    fn a_scene_starts_afresh() {
        let mut engine = engine();
        let set = ApiAction::Call {
            name: "mod.setSetting".into(),
            args: vec!["sample_a".into(), "interval".into(), 45.into()],
        };
        engine.handle(Command::Action(set));
        engine.handle(Command::Action(ApiAction::Funds { balance: 1 }));
        let interval = |engine: &Engine| {
            let autosave = engine.state().snapshot.mod_settings.iter().find(|m| m.id == "sample_a").unwrap();
            autosave.controls.iter().find(|c| c.key == "interval").unwrap().value.clone()
        };
        assert_eq!(interval(&engine), serde_json::json!(45));
        engine.select_scene("options-mods").unwrap();
        assert_eq!(interval(&engine), serde_json::json!(10));
        assert_ne!(engine.state().snapshot.funds.balance, 1);
        assert_eq!(engine.scene(), "options-mods");
    }

    /// A theme that cannot be found is refused when the engine starts, with the built-in ids listed.
    #[test]
    fn unknown_themes_are_refused() {
        let error = Engine::new(EngineConfig { theme: ThemeSource::Builtin("nope".into()), ..EngineConfig::default() })
            .err()
            .expect("refused");
        assert!(error.contains("default"), "{error}");
        let missing = ThemeSource::Dir("/no/such/folder".into());
        assert!(Engine::new(EngineConfig { theme: missing, ..EngineConfig::default() }).is_err());
    }
}
