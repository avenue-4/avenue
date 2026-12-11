//! One running UI: the themes, the last state, the rendered tree and the backend that shows it.
//!
//! The host's frame is: [`UiSession::set_state`] with this frame's snapshot (nothing happens when nothing
//! changed), [`UiSession::input`] for each event, [`UiSession::paint`]. Calls come back typed from `input`.

use serde_json::{Map, Value, json};

use crate::backend::{
    Disposition, HoverTip, PointerButton, QueryNode, Region, Size, UiBackend, UiInput, UiKey, UiLayer,
};
use crate::call::{UiAction, UiCall};
use crate::expr::truthy;
use crate::render::Renderer;
use crate::state::{UiPatch, UiStateSnapshot};
use crate::theme::{ThemeSet, UiError};
use crate::tree::{Node, TreePatch};

/// How many theme problems are shown at once.
const MAX_ERROR_TOASTS: usize = 4;

/// The `local` key that names the text field that has the keyboard (`set('editing', 'search-zones')` gives a field
/// the keyboard); the field's text is the `local` value of the name it holds.
pub const EDITING: &str = "editing";

/// The prefix of the `local` keys that remember where a clicked anchor was: a click on an element with
/// `data-anchor="sub"` (or inside one) stores the top of that element, in logical pixels, as `local['at-sub']`.
pub const ANCHOR: &str = "at-";

/// The longest text a field takes.
const MAX_TEXT: usize = 40;

/// The attribute of a field's element (the one with `data-field="<name>"`) that runs when the field gives the
/// keyboard up with something typed in it: on Enter, or on a press anywhere else (another field included). Written
/// `on:commit="..."` in a template, it is evaluated with the text as typed. Escape and a field left blank commit
/// nothing.
const COMMIT_ATTR: &str = "data-av-on-commit";

/// The `local` key that shows the focused field around its caret: `{ before, selected, after }`.
pub const FIELD: &str = "field";

/// How long the caret stays lit or dark, in seconds.
const CARET_BLINK: f32 = 0.53;

/// The caret of the focused field, in characters of its text.
struct Caret {
    field: String,
    at: usize,
    /// The other end of the selection.
    anchor: Option<usize>,
    /// How long the caret has been lit or dark.
    since: f32,
    lit: bool,
}

impl Caret {
    /// The selected characters, start and end.
    fn selection(&self) -> Option<(usize, usize)> {
        self.anchor.filter(|anchor| *anchor != self.at).map(|anchor| (anchor.min(self.at), anchor.max(self.at)))
    }

    /// Removes the selection from `text` and leaves the caret where it was. False when nothing is selected.
    fn cut(&mut self, text: &mut Vec<char>) -> bool {
        let selection = self.selection();
        if let Some((from, to)) = selection {
            text.drain(from..to);
            self.at = from;
        }
        self.anchor = None;
        selection.is_some()
    }

    /// Applies a typed character or an editing key to `text`.
    fn apply(&mut self, input: &UiInput, text: &mut Vec<char>) {
        match *input {
            UiInput::Char(c) if !c.is_control() => {
                self.cut(text);
                if text.len() < MAX_TEXT {
                    text.insert(self.at, c);
                    self.at += 1;
                }
            }
            UiInput::Key(UiKey::Backspace) => {
                if !self.cut(text) && self.at > 0 {
                    self.at -= 1;
                    text.remove(self.at);
                }
            }
            UiInput::Key(UiKey::Delete) => {
                if !self.cut(text) && self.at < text.len() {
                    text.remove(self.at);
                }
            }
            UiInput::Key(UiKey::Left) => {
                self.at = self.selection().map_or(self.at.saturating_sub(1), |(from, _)| from);
                self.anchor = None;
            }
            UiInput::Key(UiKey::Right) => {
                self.at = self.selection().map_or((self.at + 1).min(text.len()), |(_, to)| to);
                self.anchor = None;
            }
            UiInput::Key(UiKey::Home) => (self.at, self.anchor) = (0, None),
            UiInput::Key(UiKey::End) => (self.at, self.anchor) = (text.len(), None),
            UiInput::Key(UiKey::SelectAll) => (self.at, self.anchor) = (text.len(), Some(0)),
            _ => {}
        }
    }
}

/// The `local` key of the tooltip on show: `{ name, detail, x, y, below, align }`. `name` is the hovered control's
/// `title` up to its first `": "` and `detail` the rest. The plate's anchor is `x`, `y` in logical pixels: the
/// control's top middle, or its bottom middle when `below` (the control is near the top of the screen). `align` is
/// `l` or `r` when the control is near that side of the screen, and `x` is then the control's edge on that side.
pub const TIP: &str = "tip";

/// How long the pointer rests on a control before its tooltip shows, in seconds.
const TIP_DELAY: f32 = 0.35;

/// A control whose top is nearer the top of the screen than this shows its tooltip under it.
const TIP_BELOW: f32 = 160.0;

/// A control whose middle is nearer a side of the screen than this anchors its tooltip at its edge on that side.
const TIP_EDGE: f32 = 150.0;

/// The tooltip of the control under the pointer, waiting for its pause.
#[derive(Default)]
struct Hovered {
    tip: Option<HoverTip>,
    /// How long the pointer has rested on the control.
    rested: f32,
    /// A press took the tooltip away: it stays away until the pointer moves to another control.
    dismissed: bool,
}

/// What the tooltip of `tip` shows and where, as the `local.tip` value; `width` is the screen's in logical pixels.
fn tip_value(tip: &HoverTip, width: f64) -> Value {
    let (name, detail) = tip.text.split_once(": ").unwrap_or((&tip.text, ""));
    let rect = tip.rect;
    let middle = rect.x + rect.width / 2.0;
    let (align, x) = if middle < TIP_EDGE {
        ("l", rect.x)
    } else if f64::from(middle) > width - f64::from(TIP_EDGE) {
        ("r", rect.x + rect.width)
    } else {
        ("c", middle)
    };
    let below = rect.y < TIP_BELOW;
    let y = if below { rect.y + rect.height } else { rect.y };
    json!({ "name": name, "detail": detail, "x": x.round(), "y": y.round(), "below": below, "align": align })
}

/// The `on:commit` action of the element of the field `field` (the one with `data-field="<field>"`), if it has one.
fn commit_of(node: &Node, field: &str) -> Option<UiAction> {
    let element = node.as_element()?;
    if element.attr("data-field") == Some(field)
        && let Some(action) = element.attr(COMMIT_ATTR).and_then(UiAction::decode)
    {
        return Some(action);
    }
    element.children.iter().find_map(|child| commit_of(child, field))
}

/// A UI session over a backend.
pub struct UiSession<B: UiBackend> {
    backend: B,
    themes: ThemeSet,
    renderer: Renderer,
    /// The last snapshot, and its JSON form.
    last: UiStateSnapshot,
    state: Value,
    /// The UI's own state (`local.*`): open panels, chosen tabs.
    local: Map<String, Value>,
    tree: Option<Node>,
    errors: Vec<UiError>,
    renders: u64,
    hovered: Hovered,
    /// The caret of the focused field; none while no field has the keyboard.
    caret: Option<Caret>,
    /// The screen's width in logical pixels.
    width: f64,
}

impl<B: UiBackend> UiSession<B> {
    /// Starts a session: fonts and styles go to the backend, and the HUD is rendered from an empty state.
    pub fn new(backend: B, themes: ThemeSet, size: Size, scale: f32) -> UiSession<B> {
        let mut session = UiSession {
            backend,
            themes,
            renderer: Renderer::default(),
            last: UiStateSnapshot::default(),
            state: UiStateSnapshot::default().to_value(),
            local: Map::new(),
            tree: None,
            errors: Vec::new(),
            renders: 0,
            hovered: Hovered::default(),
            caret: None,
            width: 0.0,
        };
        session.resize(size, scale);
        session.install_theme();
        session
    }

    fn install_theme(&mut self) {
        self.backend.set_fonts(&self.themes.fonts());
        self.backend.set_assets(&self.themes.assets());
        self.backend.set_styles(&self.themes.stylesheets());
        self.renderer.clear();
        self.tree = None;
        self.render();
    }

    /// Renders the tree again and sends the backend what changed.
    fn render(&mut self) {
        self.follow_field();
        let before = self.errors.clone();
        self.render_once();
        // The toasts show the problems known before a render: when this one found new ones, show them now.
        if self.errors != before {
            self.render_once();
        }
    }

    /// Keeps the caret with the field that has the keyboard (a new one starts at the end of its text) and writes what
    /// the template shows of it to `local.field`.
    fn follow_field(&mut self) {
        let Some(field) = self.editing().map(str::to_owned) else {
            self.caret = None;
            self.local.remove(FIELD);
            return;
        };
        let text: Vec<char> = self.local.get(&field).and_then(Value::as_str).unwrap_or_default().chars().collect();
        let end = text.len();
        let caret = match &mut self.caret {
            Some(caret) if caret.field == field => caret,
            slot => slot.insert(Caret { field, at: end, anchor: None, since: 0.0, lit: true }),
        };
        caret.at = caret.at.min(end);
        caret.anchor = caret.anchor.map(|anchor| anchor.min(end));
        let (from, to) = caret.selection().unwrap_or((caret.at, caret.at));
        let part = |range: &[char]| range.iter().collect::<String>();
        let value =
            json!({ "before": part(&text[..from]), "selected": part(&text[from..to]), "after": part(&text[to..]) });
        self.local.insert(FIELD.into(), value);
    }

    /// Lights the caret and starts its period again, after a keystroke or a click in the field.
    fn light_caret(&mut self) {
        if let Some(caret) = &mut self.caret {
            (caret.since, caret.lit) = (0.0, true);
            self.backend.show_caret(true);
        }
    }

    fn render_once(&mut self) {
        // The state is lent to the render with `local` and the theme's problems added, and put back as it was: the
        // snapshot (the big part) is never copied.
        let mut added = 0;
        if let Some(map) = self.state.as_object_mut() {
            map.insert("local".into(), Value::Object(self.local.clone()));
            // What is wrong with the theme is shown where the player looks: as toasts.
            let toasts: Vec<Value> = self
                .themes
                .errors
                .iter()
                .chain(&self.errors)
                .take(MAX_ERROR_TOASTS)
                .enumerate()
                .map(|(i, e)| json!({ "id": format!("ui-error-{i}"), "kind": "error", "text": e.to_string() }))
                .collect();
            if let Some(Value::Array(list)) = map.get_mut("toasts") {
                added = toasts.len();
                list.extend(toasts);
            }
        }
        let (tree, errors) = self.renderer.render(&self.themes, &self.state);
        if added > 0
            && let Some(Value::Array(list)) = self.state.get_mut("toasts")
        {
            list.truncate(list.len() - added);
        }
        self.errors = errors;
        let patch = match &self.tree {
            Some(old) => TreePatch::diff(old, &tree),
            None => TreePatch::full(&tree),
        };
        if !patch.is_empty() {
            self.backend.apply(&patch);
        }
        self.tree = Some(tree);
        self.renders += 1;
    }

    /// Gives the session this frame's state. Returns what changed; when nothing did, nothing is rendered.
    pub fn set_state(&mut self, snapshot: &UiStateSnapshot) -> UiPatch {
        let patch = snapshot.patch_into(&mut self.last);
        if !patch.is_empty() {
            patch.apply(&mut self.state);
            self.render();
            if self.recheck_tip() {
                self.render();
            }
        }
        patch
    }

    /// Checks the tooltip against the control under the pointer after the HUD changed under a still pointer: a
    /// control that went away takes its tooltip along (on show or still waiting), and one that took its place waits
    /// for its own pause. True when a tooltip on show went away.
    fn recheck_tip(&mut self) -> bool {
        let Some(text) = self.hovered.tip.as_ref().map(|tip| tip.text.clone()) else { return false };
        match self.backend.hover_tip() {
            // The same control is still there: its tooltip stays as it is until the pointer moves.
            Some(tip) if tip.text == text => false,
            tip => {
                self.hovered = Hovered { tip, ..Hovered::default() };
                self.local.remove(TIP).is_some()
            }
        }
    }

    /// Routes an input event. Changes of the UI's own state are applied here; calls to the game are returned.
    pub fn input(&mut self, input: &UiInput) -> (Disposition, Vec<UiCall>) {
        if let UiInput::Char(_) | UiInput::Key(_) = input {
            return self.edit(input);
        }
        let focused = self.editing().map(str::to_owned);
        let mut result = self.backend.input(input);
        result.actions = result.actions.into_iter().flat_map(UiAction::flatten).collect();
        let mut calls = Vec::new();
        let mut local_changed = false;
        let takes_keyboard = result.actions.iter().any(|action| match action {
            UiAction::SetLocal { key, .. } => key == EDITING,
            UiAction::SetLocals(pairs) => pairs.iter().any(|(key, _)| key == EDITING),
            _ => false,
        });
        // A press outside every field takes the keyboard away from the field that had it.
        let away = match input {
            UiInput::PointerUp { button: PointerButton::Primary, .. } => !takes_keyboard,
            UiInput::PointerDown { button: PointerButton::Primary, .. } => {
                result.disposition == Disposition::PassToGame
            }
            _ => false,
        };
        if away && self.local.get(EDITING).is_some_and(truthy) {
            self.local.insert(EDITING.into(), Value::Null);
            local_changed = true;
        }
        local_changed |= self.follow_tip(input);
        // A press in a field puts the caret at the character under the pointer, as the field is laid out now.
        let pressed = match *input {
            UiInput::PointerUp { x, y, button: PointerButton::Primary } if takes_keyboard => {
                Some(self.backend.caret_at(x, y))
            }
            _ => None,
        };
        let anchor = match *input {
            UiInput::PointerUp { x, y, button: PointerButton::Primary } if !result.actions.is_empty() => {
                self.backend.anchor_at(x, y)
            }
            _ => None,
        };
        for action in result.actions {
            local_changed |= self.run_action(action, &mut calls);
        }
        // The field that had the keyboard lost it to this press: what was typed in it is committed.
        if let Some(field) = focused.filter(|field| self.editing() != Some(field.as_str())) {
            for action in self.commit_actions(&field) {
                local_changed |= self.run_action(action, &mut calls);
            }
        }
        if let Some((name, rect)) = anchor {
            let key = format!("{ANCHOR}{name}");
            let value = json!(rect.y.round());
            local_changed |= self.local.get(&key) != Some(&value);
            self.local.insert(key, value);
        }
        if let Some(at) = pressed {
            self.follow_field();
            if let (Some(caret), Some(at)) = (&mut self.caret, at) {
                (caret.at, caret.anchor) = (at, None);
                local_changed = true;
            }
        }
        if local_changed {
            self.render();
        }
        if pressed.is_some() {
            self.light_caret();
        }
        (result.disposition, calls)
    }

    /// Follows the control under the pointer for its tooltip: another control starts a new pause, a press takes the
    /// tooltip away, and so does leaving the HUD. True when a tooltip on show went away.
    fn follow_tip(&mut self, input: &UiInput) -> bool {
        match input {
            UiInput::PointerMove { .. } | UiInput::PointerUp { .. } => {
                let tip = self.backend.hover_tip();
                if tip == self.hovered.tip {
                    return false;
                }
                self.hovered = Hovered { tip, ..Hovered::default() };
            }
            UiInput::PointerDown { .. } => self.hovered.dismissed = true,
            UiInput::PointerLeave => self.hovered = Hovered::default(),
            _ => return false,
        }
        self.local.remove(TIP).is_some()
    }

    /// Runs one step of an event's action: a call goes to `calls`, a change of the UI's own state is applied. True
    /// when the UI's own state changed.
    fn run_action(&mut self, action: UiAction, calls: &mut Vec<UiCall>) -> bool {
        match action {
            UiAction::Call(call) => {
                calls.push(call);
                false
            }
            UiAction::SetLocal { key, value } => self.set_local(key, value),
            UiAction::SetLocals(pairs) => {
                pairs.into_iter().fold(false, |changed, (key, value)| self.set_local(key, value) | changed)
            }
            UiAction::Sequence(steps) => {
                steps.into_iter().fold(false, |changed, step| self.run_action(step, calls) | changed)
            }
            UiAction::ToggleLocal { key } => {
                let on = self.local.get(&key).is_some_and(truthy);
                self.local.insert(key, Value::Bool(!on));
                true
            }
        }
    }

    /// Sets one `local` value; true when it changed.
    fn set_local(&mut self, key: String, value: Value) -> bool {
        let changed = self.local.get(&key) != Some(&value);
        self.local.insert(key, value);
        changed
    }

    /// The steps of the `on:commit` of the field `field`, as the last render evaluated it (with the text typed so
    /// far); none when nothing but blanks was typed or the field has no `on:commit`.
    fn commit_actions(&self, field: &str) -> Vec<UiAction> {
        let typed = self.local.get(field).and_then(Value::as_str).is_some_and(|text| !text.trim().is_empty());
        if !typed {
            return Vec::new();
        }
        self.tree.as_ref().and_then(|tree| commit_of(tree, field)).map(UiAction::flatten).unwrap_or_default()
    }

    /// The text field that has the keyboard: the `local` key its text lives under.
    #[must_use]
    pub fn editing(&self) -> Option<&str> {
        self.local.get(EDITING).and_then(Value::as_str).filter(|key| !key.is_empty())
    }

    /// A typed character or an editing key: the focused field takes it, and the render shows the new text. Enter
    /// gives the keyboard up and commits what was typed (the calls of the field's `on:commit` come back); Escape
    /// gives it up and drops the text. With no focused field the event is the game's.
    fn edit(&mut self, input: &UiInput) -> (Disposition, Vec<UiCall>) {
        self.follow_field();
        let Some(caret) = &mut self.caret else { return (Disposition::PassToGame, Vec::new()) };
        let key = caret.field.clone();
        let mut text: Vec<char> = self.local.get(&key).and_then(Value::as_str).unwrap_or_default().chars().collect();
        let mut commit = false;
        match *input {
            UiInput::Key(UiKey::Escape) => {
                text.clear();
                self.local.insert(EDITING.into(), Value::Null);
            }
            UiInput::Key(UiKey::Enter) => {
                self.local.insert(EDITING.into(), Value::Null);
                commit = true;
            }
            _ => caret.apply(input, &mut text),
        }
        self.local.insert(key.clone(), Value::String(text.into_iter().collect()));
        let mut calls = Vec::new();
        if commit {
            for action in self.commit_actions(&key) {
                self.run_action(action, &mut calls);
            }
        }
        self.render();
        self.light_caret();
        (Disposition::Consumed, calls)
    }

    /// Who an event at this point would belong to; nothing changes.
    pub fn hit_test(&mut self, x: f32, y: f32) -> Disposition {
        self.backend.hit_test(x, y)
    }

    /// The elements matching a CSS selector.
    pub fn query(&mut self, selector: &str) -> Vec<QueryNode> {
        self.backend.query(selector)
    }

    /// Where each `<av-view>` ended up.
    pub fn view_regions(&mut self) -> Vec<Region> {
        self.backend.view_regions()
    }

    /// Clicks the first element matching a CSS selector, as a pointer press and release in its middle would.
    /// `None` when nothing matches.
    pub fn click(&mut self, selector: &str) -> Option<Vec<UiCall>> {
        let node = self.backend.query(selector).into_iter().next()?;
        let (x, y) = node.rect.center();
        let mut calls = Vec::new();
        for input in [
            UiInput::PointerMove { x, y },
            UiInput::PointerDown { x, y, button: PointerButton::Primary },
            UiInput::PointerUp { x, y, button: PointerButton::Primary },
        ] {
            calls.extend(self.input(&input).1);
        }
        Some(calls)
    }

    /// Switches to another set of themes (a theme change, or a hot reload of the same folder). The UI's own
    /// state is kept.
    pub fn reload(&mut self, themes: ThemeSet) {
        self.themes = themes;
        self.errors.clear();
        self.install_theme();
    }

    pub fn resize(&mut self, size: Size, scale: f32) {
        self.width = f64::from(size.width) / f64::from(scale.max(f32::EPSILON));
        self.backend.resize(size, scale);
    }

    /// Advances animations, blinks the caret of the focused field, and shows the hovered control's tooltip once the
    /// pointer has rested on it long enough; true when the picture changes.
    pub fn tick(&mut self, dt: f32) -> bool {
        let mut moving = self.backend.tick(dt);
        if let Some(caret) = &mut self.caret {
            caret.since += dt;
            if caret.since >= CARET_BLINK {
                let periods = (caret.since / CARET_BLINK).floor();
                caret.since -= periods * CARET_BLINK;
                if periods % 2.0 != 0.0 {
                    caret.lit = !caret.lit;
                    moving |= self.backend.show_caret(caret.lit);
                }
            }
        }
        let hovered = &mut self.hovered;
        let Some(tip) = hovered.tip.as_ref().filter(|_| !hovered.dismissed && !self.local.contains_key(TIP)) else {
            return moving;
        };
        hovered.rested += dt;
        if hovered.rested < TIP_DELAY {
            return moving;
        }
        let value = tip_value(tip, self.width);
        self.local.insert(TIP.into(), value);
        self.render();
        true
    }

    /// Paints when the picture is out of date. True when `layer` changed.
    pub fn paint(&mut self, layer: &mut UiLayer) -> bool {
        self.backend.paint(layer)
    }

    #[must_use]
    pub fn themes(&self) -> &ThemeSet {
        &self.themes
    }

    /// The last rendered tree.
    #[must_use]
    pub fn tree(&self) -> Option<&Node> {
        self.tree.as_ref()
    }

    /// The problems of the theme files and of the last render.
    #[must_use]
    pub fn errors(&self) -> Vec<UiError> {
        self.themes.errors.iter().chain(&self.errors).cloned().collect()
    }

    /// How many times the tree was rendered.
    #[must_use]
    pub fn renders(&self) -> u64 {
        self.renders
    }

    #[must_use]
    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }
}
