//! A UI session over scripted backends: what reaches the backend (theme, patches, size), what comes back to the
//! host (calls, dispositions), and how the UI's own state (open panels, the focused field, the tooltip, the caret)
//! follows the player's input.
//!
//! The test theme's `hud` template prints the `local` values the session manages, so every check reads the
//! rendered tree the way a player would see it.

use std::collections::VecDeque;
use std::sync::Arc;

use avenue_ui::session::EDITING;
use avenue_ui::state::Toast;
use avenue_ui::template::Template;
use avenue_ui::theme::ThemeLayer;
use avenue_ui::{
    Disposition, FontAsset, HoverTip, InputResult, Node, PatchOp, PointerButton, QueryNode, Rect, Region, Size,
    StyleSheet, ThemeAsset, ThemeSet, TreePatch, UiAction, UiBackend, UiCall, UiError, UiInput, UiKey, UiLayer,
    UiSession, UiStateSnapshot,
};
use serde_json::{Value, json};

/// The HUD of the test theme: one line per piece of UI state, each with an id to read it by.
const HUD: &str = "<main>\
    <p id=\"speed\">{{ speed }}</p>\
    <p id=\"panel\">{{ local.panel }}</p>\
    <p id=\"open\">{{ local.open }}</p>\
    <p id=\"search\">{{ local.search }}</p>\
    <p id=\"field\">{{ local.field.before }}[{{ local.field.selected }}]{{ local.field.after }}</p>\
    <p id=\"anchor\">{{ local['at-sub'] }}</p>\
    <p id=\"tip\">{{ local.tip.name }}|{{ local.tip.detail }}|{{ local.tip.align }}|{{ local.tip.x }}|\
    {{ local.tip.y }}|{{ local.tip.below }}</p>\
    <ul id=\"toasts\"><li av-for=\"t in toasts\">{{ t.text }}</li></ul>\
    </main>";

/// A HUD with a mistake: a call the game does not have.
const BROKEN_HUD: &str = "<main>\
    <ul id=\"toasts\"><li av-for=\"t in toasts\">{{ t.text }}</li></ul>\
    <button on:click=\"call('sim.explode')\">x</button>\
    </main>";

const SCREEN: Size = Size { width: 1280, height: 720 };

/// A backend that records every call and answers input from a script.
#[derive(Default)]
struct Mock {
    /// The trait methods that changed the backend, in call order.
    log: Vec<&'static str>,
    fonts: Vec<FontAsset>,
    styles: Vec<StyleSheet>,
    assets: Vec<ThemeAsset>,
    patches: Vec<TreePatch>,
    /// The backend's own document: every patch applied in turn.
    document: Option<Node>,
    /// The document changed since the last paint.
    dirty: bool,
    size: Size,
    scale: f32,
    inputs: Vec<UiInput>,
    /// What the next input events answer; a pass to the game once it runs out.
    script: VecDeque<InputResult>,
    hover: Option<HoverTip>,
    caret: Option<usize>,
    anchor: Option<(String, Rect)>,
    /// Every `show_caret` call.
    carets: Vec<bool>,
    moving: bool,
    ticks: Vec<f32>,
    nodes: Vec<QueryNode>,
    regions: Vec<Region>,
}

impl UiBackend for Mock {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn set_fonts(&mut self, fonts: &[FontAsset]) {
        self.log.push("fonts");
        self.fonts = fonts.to_vec();
    }

    fn set_styles(&mut self, sheets: &[StyleSheet]) {
        self.log.push("styles");
        self.styles = sheets.to_vec();
    }

    fn set_assets(&mut self, assets: &[ThemeAsset]) {
        self.log.push("assets");
        self.assets = assets.to_vec();
    }

    fn apply(&mut self, patch: &TreePatch) {
        self.log.push("apply");
        patch.apply(self.document.get_or_insert_with(|| Node::Text(String::new())));
        self.patches.push(patch.clone());
        self.dirty = true;
    }

    fn resize(&mut self, size: Size, scale: f32) {
        self.log.push("resize");
        (self.size, self.scale) = (size, scale);
        self.dirty = true;
    }

    fn input(&mut self, input: &UiInput) -> InputResult {
        self.inputs.push(*input);
        self.script.pop_front().unwrap_or_else(InputResult::pass)
    }

    fn hit_test(&mut self, x: f32, y: f32) -> Disposition {
        if self.nodes.iter().any(|node| node.rect.contains(x, y)) {
            Disposition::Consumed
        } else {
            Disposition::PassToGame
        }
    }

    fn tick(&mut self, dt: f32) -> bool {
        self.ticks.push(dt);
        self.moving
    }

    fn needs_paint(&self) -> bool {
        self.dirty
    }

    fn paint(&mut self, layer: &mut UiLayer) -> bool {
        if !self.dirty {
            return false;
        }
        let Size { width, height } = self.size;
        layer.width = width;
        layer.height = height;
        layer.pixels = vec![0; (width * height * 4) as usize];
        layer.damage = Some([0, 0, width, height]);
        self.dirty = false;
        true
    }

    fn view_regions(&mut self) -> Vec<Region> {
        self.regions.clone()
    }

    fn backdrop_regions(&mut self) -> Vec<Region> {
        Vec::new()
    }

    fn query(&mut self, selector: &str) -> Vec<QueryNode> {
        self.nodes.iter().filter(|node| selector == format!("#{}", node.id)).cloned().collect()
    }

    fn anchor_at(&mut self, _x: f32, _y: f32) -> Option<(String, Rect)> {
        self.anchor.clone()
    }

    fn caret_at(&mut self, _x: f32, _y: f32) -> Option<usize> {
        self.caret
    }

    fn show_caret(&mut self, on: bool) -> bool {
        self.carets.push(on);
        true
    }

    fn hover_tip(&mut self) -> Option<HoverTip> {
        self.hover.clone()
    }
}

/// A backend with only the required methods: everything optional keeps the trait's default.
#[derive(Default)]
struct Bare {
    script: VecDeque<InputResult>,
}

impl UiBackend for Bare {
    fn name(&self) -> &'static str {
        "bare"
    }

    fn set_fonts(&mut self, _fonts: &[FontAsset]) {}

    fn set_styles(&mut self, _sheets: &[StyleSheet]) {}

    fn apply(&mut self, _patch: &TreePatch) {}

    fn resize(&mut self, _size: Size, _scale: f32) {}

    fn input(&mut self, _input: &UiInput) -> InputResult {
        self.script.pop_front().unwrap_or_else(InputResult::pass)
    }

    fn hit_test(&mut self, _x: f32, _y: f32) -> Disposition {
        Disposition::PassToGame
    }

    fn tick(&mut self, _dt: f32) -> bool {
        false
    }

    fn needs_paint(&self) -> bool {
        false
    }

    fn paint(&mut self, _layer: &mut UiLayer) -> bool {
        false
    }

    fn view_regions(&mut self) -> Vec<Region> {
        Vec::new()
    }

    fn backdrop_regions(&mut self) -> Vec<Region> {
        Vec::new()
    }

    fn query(&mut self, _selector: &str) -> Vec<QueryNode> {
        Vec::new()
    }
}

/// A one-layer theme set whose `hud` is `hud`, with one stylesheet, one font and one picture.
fn themes_with(id: &str, hud: &str) -> ThemeSet {
    let mut layer = ThemeLayer { id: id.into(), name: id.into(), ..ThemeLayer::default() };
    layer.templates.insert("hud".into(), Template::parse(hud).unwrap());
    layer.styles.push(StyleSheet { layer: "theme".into(), name: format!("{id}/theme.css"), css: "main{}".into() });
    layer.fonts.push(FontAsset { name: format!("{id}.ttf"), bytes: Arc::new(vec![1, 2, 3]) });
    let asset = ThemeAsset { path: "tex/grain.png".into(), bytes: Arc::new(id.as_bytes().to_vec()) };
    layer.assets.insert(asset.path.clone(), asset);
    let mut themes = ThemeSet::default();
    themes.layers.push(layer);
    themes
}

fn themes() -> ThemeSet {
    themes_with("test", HUD)
}

fn session() -> UiSession<Mock> {
    UiSession::new(Mock::default(), themes(), SCREEN, 1.0)
}

/// The node with the `id` attribute `id`.
fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    let element = node.as_element()?;
    if element.attr("id") == Some(id) {
        return Some(node);
    }
    element.children.iter().find_map(|child| find(child, id))
}

/// The text the element `id` shows.
fn shown<B: UiBackend>(session: &UiSession<B>, id: &str) -> String {
    let tree = session.tree().expect("a rendered tree");
    find(tree, id).unwrap_or_else(|| panic!("no #{id} in {}", tree.to_html())).text_content()
}

/// The texts of the toast list.
fn toasts<B: UiBackend>(session: &UiSession<B>) -> Vec<String> {
    let list = find(session.tree().unwrap(), "toasts").unwrap().as_element().unwrap();
    list.children.iter().map(Node::text_content).collect()
}

fn up(x: f32, y: f32) -> UiInput {
    UiInput::PointerUp { x, y, button: PointerButton::Primary }
}

fn down(x: f32, y: f32) -> UiInput {
    UiInput::PointerDown { x, y, button: PointerButton::Primary }
}

fn set(key: &str, value: Value) -> UiAction {
    UiAction::SetLocal { key: key.into(), value }
}

fn clicked(actions: Vec<UiAction>) -> InputResult {
    InputResult { disposition: Disposition::Consumed, actions }
}

/// A primary click whose element runs `actions`; returns the calls for the game.
fn press<B: UiBackend>(session: &mut UiSession<B>, script: impl FnOnce(&mut B, InputResult)) -> Vec<UiCall> {
    script(session.backend_mut(), InputResult::consumed());
    let (disposition, calls) = session.input(&up(10.0, 10.0));
    assert_eq!(disposition, Disposition::Consumed);
    calls
}

fn press_mock(session: &mut UiSession<Mock>, actions: Vec<UiAction>) -> Vec<UiCall> {
    press(session, |mock, _| mock.script.push_back(clicked(actions)))
}

/// Gives the field `search` the keyboard with `text` in it; the backend puts the caret at `caret`.
fn focus(session: &mut UiSession<Mock>, text: &str, caret: Option<usize>) {
    session.backend_mut().caret = caret;
    let take = UiAction::SetLocals(vec![("search".into(), json!(text)), (EDITING.into(), json!("search"))]);
    press_mock(session, vec![take]);
}

fn key(session: &mut UiSession<Mock>, key: UiKey) -> Disposition {
    session.input(&UiInput::Key(key)).0
}

fn type_text(session: &mut UiSession<Mock>, text: &str) {
    for c in text.chars() {
        assert_eq!(session.input(&UiInput::Char(c)), (Disposition::Consumed, Vec::new()));
    }
}

fn error(message: &str) -> UiError {
    UiError { source: "test".into(), file: "theme.css".into(), line: 3, message: message.into() }
}

fn tip(text: &str, x: f32, y: f32, width: f32, height: f32) -> Option<HoverTip> {
    Some(HoverTip { text: text.into(), rect: Rect { x, y, width, height } })
}

/// Hovers a control and rests on it long enough for its tooltip.
fn rest_on(session: &mut UiSession<Mock>, hover: Option<HoverTip>) {
    session.backend_mut().hover = hover;
    session.input(&UiInput::PointerMove { x: 1.0, y: 1.0 });
    assert!(session.tick(0.5));
}

// ---------------------------------------------------------------------------------------------------------------
// Lifecycle: start, state, theme reload.

/// A new session sizes the backend first, then hands it the theme's fonts, pictures and styles, and only then the
/// first render: the backend can lay the tree out with everything it needs already there.
#[test]
fn a_new_session_sizes_installs_the_theme_then_renders_once() {
    let session = session();
    let mock = session.backend();
    assert_eq!(mock.log, ["resize", "fonts", "assets", "styles", "apply"]);
    assert_eq!((mock.size, mock.scale), (SCREEN, 1.0));
    assert_eq!(mock.fonts.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["test.ttf"]);
    assert_eq!(mock.assets.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(), ["tex/grain.png"]);
    assert_eq!(mock.styles.len(), 2, "the layer declaration and the theme's sheet");
    assert_eq!(mock.styles[0].css.trim(), "@layer core, theme, mod;");
    assert_eq!(mock.styles[1].name, "test/theme.css");
    assert_eq!(mock.patches.len(), 1);
    assert!(matches!(mock.patches[0].ops.as_slice(), [PatchOp::Replace(_)]), "the first render is a whole tree");
    assert_eq!(mock.document.as_ref(), session.tree());
    assert_eq!(session.renders(), 1);
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(mock.name(), "mock");
    assert_eq!(session.themes().id(), "test");
    let root = session.tree().unwrap().as_element().unwrap();
    assert_eq!(root.attr("id"), Some("av-root"));
    assert_eq!(root.attr("data-av-theme"), Some("test"));
    assert_eq!(shown(&session, "speed"), "0");
}

/// The host hands over a snapshot every frame; a frame where nothing changed costs no render and no patch.
#[test]
fn an_unchanged_snapshot_renders_nothing() {
    let mut session = session();
    let patch = session.set_state(&UiStateSnapshot::default());
    assert!(patch.is_empty());
    assert_eq!(session.renders(), 1);
    assert_eq!(session.backend().patches.len(), 1);
}

/// A changed field is rendered again and only the text that shows it goes to the backend: the backend keeps its
/// document nodes (and their layout) for everything else.
#[test]
fn a_changed_snapshot_patches_only_the_text_that_shows_it() {
    let mut session = session();
    let patch = session.set_state(&UiStateSnapshot { speed: 2, ..UiStateSnapshot::default() });
    assert!(patch.touches("speed"));
    assert_eq!(patch.changed.len(), 1);
    assert_eq!(session.renders(), 2);
    let last = session.backend().patches.last().unwrap();
    assert_eq!(last.ops, [PatchOp::SetText { path: vec![0, 0, 0], text: "2".into() }]);
    assert_eq!(shown(&session, "speed"), "2");
    assert_eq!(session.backend().document.as_ref(), session.tree());
}

/// A change the templates do not show is rendered (the session cannot know that before rendering) but the backend
/// is not disturbed: an empty patch is never sent.
#[test]
fn a_change_nothing_shows_sends_no_patch() {
    let mut session = session();
    let patch = session.set_state(&UiStateSnapshot { scene: "region".into(), ..UiStateSnapshot::default() });
    assert!(patch.touches("scene"));
    assert_eq!(session.renders(), 2);
    assert_eq!(session.backend().patches.len(), 1);
    assert!(!session.backend().log[5..].contains(&"apply"));
}

/// Whatever the frames do (a list grows, shrinks, empties), the backend's document, built from the patches alone,
/// is always the session's tree.
#[test]
fn the_backend_document_follows_every_render() {
    let mut session = session();
    let toast = |id: &str| Toast { id: id.into(), kind: "info".into(), text: format!("toast {id}") };
    let frames = [
        vec![toast("a")],
        vec![toast("a"), toast("b"), toast("c")],
        vec![toast("c")],
        vec![],
        vec![toast("d"), toast("e")],
    ];
    for (speed, list) in frames.into_iter().enumerate() {
        let snapshot = UiStateSnapshot { speed: speed as u8, toasts: list.clone(), ..UiStateSnapshot::default() };
        session.set_state(&snapshot);
        assert_eq!(session.backend().document.as_ref(), session.tree(), "frame {speed}");
        assert_eq!(toasts(&session), list.iter().map(|t| t.text.clone()).collect::<Vec<_>>());
    }
    assert_eq!(session.renders(), 6);
}

/// What is wrong with the theme is shown where the player looks, after the game's own toasts; the problems are
/// lent to the render only, so they never pile up in the state from frame to frame.
#[test]
fn theme_problems_show_as_toasts_after_the_game_toasts() {
    let mut themes = themes();
    themes.errors = vec![error("first"), error("second")];
    let mut session = UiSession::new(Mock::default(), themes, SCREEN, 1.0);
    assert_eq!(toasts(&session), ["test/theme.css:3: first", "test/theme.css:3: second"]);
    assert_eq!(session.errors().len(), 2);
    let hello = Toast { id: "t".into(), kind: "info".into(), text: "Hello".into() };
    session.set_state(&UiStateSnapshot { toasts: vec![hello], ..UiStateSnapshot::default() });
    assert_eq!(toasts(&session), ["Hello", "test/theme.css:3: first", "test/theme.css:3: second"]);
    session.set_state(&UiStateSnapshot { speed: 1, ..UiStateSnapshot::default() });
    assert_eq!(toasts(&session), ["test/theme.css:3: first", "test/theme.css:3: second"]);
    session.set_state(&UiStateSnapshot { speed: 2, ..UiStateSnapshot::default() });
    assert_eq!(toasts(&session).len(), 2, "the problems are shown once, not once per frame");
}

/// A theme with many problems does not bury the screen in toasts: four at most, while the full list stays
/// available to the host's log.
#[test]
fn at_most_four_problems_are_toasted() {
    let mut themes = themes();
    themes.errors = (0..6).map(|i| error(&format!("problem {i}"))).collect();
    let session = UiSession::new(Mock::default(), themes, SCREEN, 1.0);
    assert_eq!(toasts(&session).len(), 4);
    assert_eq!(toasts(&session)[3], "test/theme.css:3: problem 3");
    assert_eq!(session.errors().len(), 6);
}

/// A mistake the render finds (a call the game does not have) is toasted in the same frame: the session renders a
/// second time to show it, and not again while the same problem stays.
#[test]
fn a_template_mistake_is_toasted_in_the_frame_that_finds_it() {
    let mut session = UiSession::new(Mock::default(), themes_with("broken", BROKEN_HUD), SCREEN, 1.0);
    assert_eq!(session.renders(), 2);
    let errors = session.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].message.contains("sim.explode"), "{errors:?}");
    assert_eq!(toasts(&session), [errors[0].to_string()]);
    session.set_state(&UiStateSnapshot { speed: 3, ..UiStateSnapshot::default() });
    assert_eq!(session.renders(), 3, "a known problem costs no second render");
    assert_eq!(session.backend().document.as_ref(), session.tree());
}

/// A theme change (or a hot reload) sends the new fonts, pictures and styles and a whole new tree, forgets the old
/// theme's problems, and keeps the UI's own state: the open panel stays open.
#[test]
fn a_reload_installs_the_new_theme_and_keeps_the_ui_state() {
    let mut session = UiSession::new(Mock::default(), themes_with("broken", BROKEN_HUD), SCREEN, 1.0);
    assert_eq!(session.errors().len(), 1);
    press_mock(&mut session, vec![set("panel", json!("budget"))]);
    let logged = session.backend().log.len();
    let renders = session.renders();
    session.reload(themes_with("fixed", HUD));
    let mock = session.backend();
    assert_eq!(mock.log[logged..], ["fonts", "assets", "styles", "apply"]);
    assert_eq!(mock.fonts[0].name, "fixed.ttf");
    assert_eq!(mock.assets[0].bytes.as_slice(), b"fixed");
    assert_eq!(mock.styles[1].name, "fixed/theme.css");
    assert!(matches!(mock.patches.last().unwrap().ops.as_slice(), [PatchOp::Replace(_)]));
    assert_eq!(mock.document.as_ref(), session.tree());
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(session.renders(), renders + 1);
    assert_eq!(session.themes().id(), "fixed");
    assert_eq!(shown(&session, "panel"), "budget");
}

/// Reloading onto a broken theme reports its problems straight away, as toasts.
#[test]
fn a_reload_onto_a_broken_theme_toasts_its_problem() {
    let mut session = session();
    session.reload(themes_with("broken", BROKEN_HUD));
    assert_eq!(session.errors().len(), 1);
    assert_eq!(toasts(&session).len(), 1);
    assert_eq!(session.renders(), 3, "the first render, and two for the broken theme");
}

// ---------------------------------------------------------------------------------------------------------------
// Input: actions, calls, local state.

/// A click returns its calls to the host and applies its changes of the UI's own state at once.
#[test]
fn a_click_returns_its_calls_and_applies_its_local_changes() {
    let mut session = session();
    let calls = press_mock(&mut session, vec![UiAction::Call(UiCall::SimSetSpeed(2)), set("panel", json!("budget"))]);
    assert_eq!(calls, [UiCall::SimSetSpeed(2)]);
    assert_eq!(shown(&session, "panel"), "budget");
    assert_eq!(session.renders(), 2);
    assert_eq!(session.backend().inputs, [up(10.0, 10.0)]);
    assert_eq!(session.backend().document.as_ref(), session.tree());
}

/// Setting a local to the value it has changes nothing on screen, so nothing is rendered.
#[test]
fn setting_a_local_to_its_own_value_renders_nothing() {
    let mut session = session();
    press_mock(&mut session, vec![set("panel", json!("budget"))]);
    let renders = session.renders();
    press_mock(&mut session, vec![set("panel", json!("budget"))]);
    press_mock(&mut session, vec![UiAction::SetLocals(vec![("panel".into(), json!("budget"))])]);
    assert_eq!(session.renders(), renders);
}

/// A click that only calls the game renders nothing: the game's answer comes back with the next snapshot.
#[test]
fn a_click_that_only_calls_the_game_renders_nothing() {
    let mut session = session();
    let calls = press_mock(&mut session, vec![UiAction::Call(UiCall::ToolCancel)]);
    assert_eq!(calls, [UiCall::ToolCancel]);
    assert_eq!(session.renders(), 1);
}

/// `a; b` runs in order, nested sequences included: the calls come back in order and the last write of a key wins.
#[test]
fn a_sequence_is_spread_out_and_run_in_order() {
    let mut session = session();
    let calls = press_mock(
        &mut session,
        vec![UiAction::Sequence(vec![
            set("panel", json!("first")),
            UiAction::Call(UiCall::ToolCancel),
            UiAction::Sequence(vec![set("panel", json!("second")), UiAction::Call(UiCall::QueryClose)]),
        ])],
    );
    assert_eq!(calls, [UiCall::ToolCancel, UiCall::QueryClose]);
    assert_eq!(shown(&session, "panel"), "second");
}

/// `set('a', 1, 'b', 2)` changes several keys with one click.
#[test]
fn set_locals_changes_several_keys_with_one_click() {
    let mut session = session();
    press_mock(
        &mut session,
        vec![UiAction::SetLocals(vec![("panel".into(), json!("zones")), ("search".into(), json!("road"))])],
    );
    assert_eq!(shown(&session, "panel"), "zones");
    assert_eq!(shown(&session, "search"), "road");
    assert_eq!(session.renders(), 2, "one render for the whole click");
}

/// `toggle('open')` flips a local on each click, starting from off.
#[test]
fn toggle_flips_a_local_on_each_click() {
    let mut session = session();
    let toggle = || vec![UiAction::ToggleLocal { key: "open".into() }];
    press_mock(&mut session, toggle());
    assert_eq!(shown(&session, "open"), "true");
    press_mock(&mut session, toggle());
    assert_eq!(shown(&session, "open"), "false");
    press_mock(&mut session, vec![set("open", json!("yes")), UiAction::ToggleLocal { key: "open".into() }]);
    assert_eq!(shown(&session, "open"), "false", "a truthy value toggles off");
}

/// Who an event belongs to is the backend's answer, for every kind of event.
#[test]
fn the_disposition_is_the_backends() {
    let mut session = session();
    session.backend_mut().script.extend([InputResult::consumed(), InputResult::pass(), InputResult::consumed()]);
    let wheel = UiInput::Wheel { x: 5.0, y: 5.0, dx: 0.0, dy: -1.0 };
    let pinch = UiInput::Pinch { x: 5.0, y: 5.0, scale: 1.1 };
    let pan = UiInput::Pan { x: 5.0, y: 5.0, dx: 3.0, dy: 0.0 };
    assert_eq!(session.input(&wheel), (Disposition::Consumed, Vec::new()));
    assert_eq!(session.input(&pinch), (Disposition::PassToGame, Vec::new()));
    assert_eq!(session.input(&pan), (Disposition::Consumed, Vec::new()));
    assert_eq!(session.backend().inputs, [wheel, pinch, pan]);
    assert_eq!(session.renders(), 1);
}

/// With no field focused, typing is the game's (its keyboard shortcuts) and the backend never sees it.
#[test]
fn keys_without_a_focused_field_belong_to_the_game() {
    let mut session = session();
    for input in [UiInput::Char('a'), UiInput::Key(UiKey::Backspace), UiInput::Key(UiKey::Escape)] {
        assert_eq!(session.input(&input), (Disposition::PassToGame, Vec::new()));
    }
    assert!(session.backend().inputs.is_empty());
    assert_eq!(session.renders(), 1);
    assert_eq!(session.editing(), None);
}

/// An empty field name is no field: the keyboard stays the game's.
#[test]
fn an_empty_field_name_takes_no_keyboard() {
    let mut session = session();
    press_mock(&mut session, vec![set(EDITING, json!(""))]);
    assert_eq!(session.editing(), None);
    assert_eq!(session.input(&UiInput::Char('x')).0, Disposition::PassToGame);
}

// ---------------------------------------------------------------------------------------------------------------
// Text fields: focus, caret, editing keys.

/// A click on a field gives it the keyboard with the caret where the pointer was, and lights the caret.
#[test]
fn a_click_on_a_field_puts_the_caret_under_the_pointer() {
    let mut session = session();
    focus(&mut session, "avenue", Some(2));
    assert_eq!(session.editing(), Some("search"));
    assert_eq!(shown(&session, "field"), "av[]enue");
    assert_eq!(session.backend().carets, [true]);
}

/// Typed characters go in at the caret, the caret moves on, and the game never sees them.
#[test]
fn typing_inserts_at_the_caret() {
    let mut session = session();
    focus(&mut session, "avenue", Some(2));
    let inputs = session.backend().inputs.len();
    type_text(&mut session, "Xy");
    assert_eq!(shown(&session, "search"), "avXyenue");
    assert_eq!(shown(&session, "field"), "avXy[]enue");
    assert_eq!(session.backend().inputs.len(), inputs, "keystrokes are not hit-tested");
}

/// The arrows, Home and End move the caret, never past the text; Backspace and Delete take the character before
/// and after it.
#[test]
fn editing_keys_move_the_caret_and_delete_around_it() {
    let mut session = session();
    focus(&mut session, "road", Some(1));
    let mut step = |k: UiKey, field: &str| {
        assert_eq!(key(&mut session, k), Disposition::Consumed);
        assert_eq!(shown(&session, "field"), field, "after {k:?}");
    };
    step(UiKey::Left, "[]road");
    step(UiKey::Left, "[]road");
    step(UiKey::Backspace, "[]road");
    step(UiKey::End, "road[]");
    step(UiKey::Right, "road[]");
    step(UiKey::Delete, "road[]");
    step(UiKey::Backspace, "roa[]");
    step(UiKey::Home, "[]roa");
    step(UiKey::Delete, "[]oa");
    step(UiKey::Right, "o[]a");
    assert_eq!(shown(&session, "search"), "oa");
}

/// Select-all marks the whole text; the next character replaces it.
#[test]
fn select_all_then_typing_replaces_the_text() {
    let mut session = session();
    focus(&mut session, "avenue", None);
    key(&mut session, UiKey::SelectAll);
    assert_eq!(shown(&session, "field"), "[avenue]");
    type_text(&mut session, "Z");
    assert_eq!(shown(&session, "field"), "Z[]");
    assert_eq!(shown(&session, "search"), "Z");
}

/// An arrow on a selection drops it and puts the caret at the selection's edge on that side.
#[test]
fn an_arrow_collapses_the_selection_to_its_edge() {
    let mut session = session();
    focus(&mut session, "avenue", Some(3));
    key(&mut session, UiKey::SelectAll);
    key(&mut session, UiKey::Left);
    assert_eq!(shown(&session, "field"), "[]avenue");
    key(&mut session, UiKey::SelectAll);
    key(&mut session, UiKey::Right);
    assert_eq!(shown(&session, "field"), "avenue[]");
}

/// Backspace and Delete on a selection take the selection only.
#[test]
fn backspace_and_delete_take_the_selection() {
    for k in [UiKey::Backspace, UiKey::Delete] {
        let mut session = session();
        focus(&mut session, "avenue", None);
        key(&mut session, UiKey::SelectAll);
        key(&mut session, k);
        assert_eq!(shown(&session, "search"), "", "{k:?}");
        assert_eq!(shown(&session, "field"), "[]", "{k:?}");
    }
}

/// Select-all on an empty field selects nothing; on text, Home drops the selection and goes to the start.
#[test]
fn select_all_on_an_empty_field_selects_nothing() {
    let mut session = session();
    focus(&mut session, "", None);
    key(&mut session, UiKey::SelectAll);
    assert_eq!(shown(&session, "field"), "[]");
    type_text(&mut session, "ab");
    key(&mut session, UiKey::SelectAll);
    key(&mut session, UiKey::Home);
    assert_eq!(shown(&session, "field"), "[]ab");
}

/// Control characters (a tab, a bell, a newline) are taken by the field but change nothing.
#[test]
fn control_characters_change_nothing() {
    let mut session = session();
    focus(&mut session, "road", None);
    type_text(&mut session, "\t\u{7}\n");
    assert_eq!(shown(&session, "search"), "road");
    assert_eq!(shown(&session, "field"), "road[]");
}

/// A field holds 40 characters; the rest of a paste or a held key is dropped, and replacing a selection at the
/// limit still works.
#[test]
fn a_field_holds_at_most_forty_characters() {
    let mut session = session();
    focus(&mut session, "", None);
    type_text(&mut session, &"a".repeat(45));
    assert_eq!(shown(&session, "search").chars().count(), 40);
    key(&mut session, UiKey::Left);
    type_text(&mut session, "b");
    assert!(!shown(&session, "search").contains('b'), "a full field takes nothing in the middle either");
    key(&mut session, UiKey::SelectAll);
    type_text(&mut session, "c");
    assert_eq!(shown(&session, "search"), "c");
}

/// Characters outside ASCII count as one each, for the caret and the limit alike.
#[test]
fn the_caret_counts_characters_not_bytes() {
    let mut session = session();
    focus(&mut session, "são", Some(2));
    type_text(&mut session, "ç");
    assert_eq!(shown(&session, "field"), "sãç[]o");
    key(&mut session, UiKey::Backspace);
    key(&mut session, UiKey::Backspace);
    assert_eq!(shown(&session, "field"), "s[]o");
}

/// Escape empties the field and gives the keyboard back to the game.
#[test]
fn escape_clears_the_field_and_leaves_it() {
    let mut session = session();
    focus(&mut session, "avenue", None);
    assert_eq!(key(&mut session, UiKey::Escape), Disposition::Consumed);
    assert_eq!(session.editing(), None);
    assert_eq!(shown(&session, "search"), "");
    assert_eq!(shown(&session, "field"), "[]", "an unfocused field shows no caret");
    assert_eq!(session.input(&UiInput::Char('q')).0, Disposition::PassToGame);
}

/// Enter leaves the field and keeps what was typed.
#[test]
fn enter_leaves_the_field_keeping_its_text() {
    let mut session = session();
    focus(&mut session, "avenue", None);
    type_text(&mut session, "s");
    assert_eq!(key(&mut session, UiKey::Enter), Disposition::Consumed);
    assert_eq!(session.editing(), None);
    assert_eq!(shown(&session, "search"), "avenues");
    assert_eq!(key(&mut session, UiKey::Home), Disposition::PassToGame);
}

/// A primary click anywhere but a field, or a press the UI does not take, takes the keyboard away from the field;
/// a press on the UI itself or another button's click does not.
#[test]
fn a_press_outside_the_field_takes_the_keyboard_away() {
    let mut session = session();
    focus(&mut session, "avenue", None);
    session.backend_mut().script.push_back(InputResult::consumed());
    session.input(&down(5.0, 5.0));
    assert_eq!(session.editing(), Some("search"), "a press on the UI keeps the field");
    let secondary = UiInput::PointerUp { x: 5.0, y: 5.0, button: PointerButton::Secondary };
    session.input(&secondary);
    assert_eq!(session.editing(), Some("search"), "only the primary button leaves the field");
    press(&mut session, |mock, consumed| mock.script.push_back(consumed));
    assert_eq!(session.editing(), None, "a click elsewhere leaves the field");
    assert_eq!(shown(&session, "search"), "avenue");

    focus(&mut session, "avenue", None);
    session.input(&down(5.0, 5.0));
    assert_eq!(session.editing(), None, "a press that goes to the city leaves the field");
}

/// A caret the backend places past the end of the text stops at the end.
#[test]
fn a_caret_past_the_end_stops_at_the_end() {
    let mut session = session();
    focus(&mut session, "ab", Some(99));
    assert_eq!(shown(&session, "field"), "ab[]");
    type_text(&mut session, "c");
    assert_eq!(shown(&session, "search"), "abc");
}

/// Moving to another field starts its caret at the end of its own text.
#[test]
fn another_field_starts_with_the_caret_at_its_end() {
    let mut session = session();
    focus(&mut session, "avenue", Some(1));
    session.backend_mut().caret = None;
    press_mock(
        &mut session,
        vec![UiAction::SetLocals(vec![("name".into(), json!("Porto")), (EDITING.into(), json!("name"))])],
    );
    assert_eq!(session.editing(), Some("name"));
    assert_eq!(shown(&session, "field"), "Porto[]");
    type_text(&mut session, "!");
    assert_eq!(shown(&session, "search"), "avenue", "the first field is left alone");
    assert_eq!(shown(&session, "field"), "Porto![]");
}

/// A second click inside the focused field moves its caret there.
#[test]
fn a_click_inside_the_focused_field_moves_the_caret() {
    let mut session = session();
    focus(&mut session, "avenue", None);
    session.backend_mut().caret = Some(0);
    press_mock(&mut session, vec![set(EDITING, json!("search"))]);
    assert_eq!(shown(&session, "field"), "[]avenue");
}

/// An engine without a text layout places no caret: a focused field puts it at the end of its text.
#[test]
fn a_backend_without_a_layout_puts_the_caret_at_the_end() {
    let mut session = UiSession::new(Bare::default(), themes(), SCREEN, 1.0);
    let take = UiAction::SetLocals(vec![("search".into(), json!("road")), (EDITING.into(), json!("search"))]);
    press(&mut session, |bare, _| bare.script.push_back(clicked(vec![take])));
    assert_eq!(shown(&session, "field"), "road[]");
    assert!(!session.tick(0.6), "a backend that draws no caret reports no change for its blink");
    assert_eq!(session.backend().name(), "bare");
}

/// A HUD with a quantity field: its element names the field (`data-field`) and says what typing in it commits.
const QUANTITY_HUD: &str = "<main>\
    <p id=\"qty\">{{ local.qty }}</p>\
    <div data-field=\"qty\" on:commit=\"call('mod.setSetting', 'sample_a', 'interval', local.qty); set('qty', '')\">\
    {{ local.qty }}</div>\
    </main>";

fn quantity_session() -> UiSession<Mock> {
    UiSession::new(Mock::default(), themes_with("test", QUANTITY_HUD), SCREEN, 1.0)
}

/// Gives the quantity field the keyboard, empty, and types `text` into it.
fn type_quantity(session: &mut UiSession<Mock>, text: &str) {
    press_mock(session, vec![set(EDITING, json!("qty"))]);
    assert_eq!(session.editing(), Some("qty"));
    type_text(session, text);
}

fn interval(value: &str) -> UiCall {
    UiCall::ModSetSetting { mod_id: "sample_a".into(), key: "interval".into(), value: json!(value) }
}

/// Enter gives the keyboard up and runs the field's `on:commit` with what was typed: the game gets the call, and the
/// commit's own local changes (clearing the field) apply.
#[test]
fn enter_commits_what_was_typed() {
    let mut session = quantity_session();
    type_quantity(&mut session, "45");
    assert_eq!(shown(&session, "qty"), "45");
    assert_eq!(session.input(&UiInput::Key(UiKey::Enter)), (Disposition::Consumed, vec![interval("45")]));
    assert_eq!(session.editing(), None);
    assert_eq!(shown(&session, "qty"), "", "the commit cleared the field");
}

/// A press anywhere else takes the keyboard away from the field and commits what was typed, as Enter does.
#[test]
fn a_press_elsewhere_commits_the_field() {
    let mut session = quantity_session();
    type_quantity(&mut session, "7");
    assert_eq!(press_mock(&mut session, Vec::new()), [interval("7")]);
    assert_eq!(session.editing(), None);
    let mut session = quantity_session();
    type_quantity(&mut session, "12");
    session.backend_mut().script.push_back(InputResult::pass());
    assert_eq!(session.input(&down(500.0, 500.0)).1, [interval("12")], "a press on the city commits it too");
}

/// Moving to another field commits the first one; the click's own calls come first.
#[test]
fn moving_to_another_field_commits_the_first() {
    let mut session = quantity_session();
    type_quantity(&mut session, "3");
    let calls = press_mock(&mut session, vec![UiAction::Call(UiCall::ToolCancel), set(EDITING, json!("search"))]);
    assert_eq!(calls, [UiCall::ToolCancel, interval("3")]);
    assert_eq!(session.editing(), Some("search"));
}

/// Escape drops what was typed and commits nothing; a field left with nothing typed in it commits nothing either,
/// and neither does a field whose element has no `on:commit`.
#[test]
fn escape_and_an_empty_field_commit_nothing() {
    let mut quantity = quantity_session();
    type_quantity(&mut quantity, "9");
    assert_eq!(quantity.input(&UiInput::Key(UiKey::Escape)), (Disposition::Consumed, Vec::new()));
    assert_eq!(shown(&quantity, "qty"), "");
    type_quantity(&mut quantity, "");
    assert_eq!(quantity.input(&UiInput::Key(UiKey::Enter)), (Disposition::Consumed, Vec::new()));
    type_quantity(&mut quantity, "  ");
    assert_eq!(press_mock(&mut quantity, Vec::new()), Vec::new(), "blanks are nothing typed");
    let mut plain = session();
    focus(&mut plain, "road", None);
    assert_eq!(plain.input(&UiInput::Key(UiKey::Enter)), (Disposition::Consumed, Vec::new()));
}

/// A click on the focused field itself keeps the keyboard there and commits nothing.
#[test]
fn a_click_inside_the_focused_field_commits_nothing() {
    let mut session = quantity_session();
    type_quantity(&mut session, "5");
    assert_eq!(press_mock(&mut session, vec![set(EDITING, json!("qty"))]), Vec::new());
    assert_eq!(shown(&session, "qty"), "5");
}

// ---------------------------------------------------------------------------------------------------------------
// The caret's blink, anchors, tooltips.

/// The caret blinks while a field has the keyboard: it goes dark after an odd number of half-periods, and a
/// keystroke lights it again.
#[test]
fn the_caret_blinks_and_a_keystroke_lights_it() {
    let mut session = session();
    focus(&mut session, "road", None);
    assert_eq!(session.backend().carets, [true]);
    assert!(!session.tick(0.3));
    assert!(session.tick(0.3), "0.6 s: one half-period went by");
    assert_eq!(session.backend().carets, [true, false]);
    assert!(!session.tick(1.06), "two half-periods: lit again and dark again, no change");
    assert_eq!(session.backend().carets, [true, false]);
    type_text(&mut session, "s");
    assert_eq!(session.backend().carets, [true, false, true]);
}

/// Without a focused field nothing blinks; the tick only reports the backend's animations.
#[test]
fn the_tick_reports_the_backends_animations() {
    let mut session = session();
    assert!(!session.tick(0.6));
    session.backend_mut().moving = true;
    assert!(session.tick(0.25));
    assert_eq!(session.backend().ticks, [0.6, 0.25]);
    assert!(session.backend().carets.is_empty());
}

/// A click on an element inside a `data-anchor` remembers the anchor's top, rounded, so a menu it opens stands
/// level with it; the same place again changes nothing.
#[test]
fn a_click_remembers_the_top_of_its_anchor() {
    let mut session = session();
    session.backend_mut().anchor = Some(("sub".into(), Rect { x: 0.0, y: 123.6, width: 40.0, height: 20.0 }));
    press_mock(&mut session, vec![UiAction::Call(UiCall::ToolCancel)]);
    assert_eq!(shown(&session, "anchor"), "124");
    let renders = session.renders();
    press_mock(&mut session, vec![UiAction::Call(UiCall::ToolCancel)]);
    assert_eq!(session.renders(), renders, "the same anchor in the same place renders nothing");
    session.backend_mut().anchor = Some(("sub".into(), Rect { x: 0.0, y: 300.0, width: 40.0, height: 20.0 }));
    press(&mut session, |mock, consumed| mock.script.push_back(consumed));
    assert_eq!(shown(&session, "anchor"), "124", "a click that runs nothing does not move the anchor");
}

/// A tooltip waits for the pointer to rest on its control, then shows the title split into name and detail,
/// centred over the control.
#[test]
fn a_tooltip_waits_for_the_pointer_to_rest() {
    let mut session = session();
    session.backend_mut().hover = tip("Budget: Opens the budget", 600.0, 500.0, 80.0, 20.0);
    session.input(&UiInput::PointerMove { x: 640.0, y: 510.0 });
    assert!(!session.tick(0.2));
    assert_eq!(shown(&session, "tip"), "|||||");
    assert!(session.tick(0.2));
    assert_eq!(shown(&session, "tip"), "Budget|Opens the budget|c|640|500|false");
    let renders = session.renders();
    assert!(!session.tick(1.0), "a tooltip on show is not rendered again");
    assert_eq!(session.renders(), renders);
}

/// A title without `": "` is all name.
#[test]
fn a_title_without_detail_is_all_name() {
    let mut session = session();
    rest_on(&mut session, tip("Pause", 600.0, 500.0, 80.0, 20.0));
    assert_eq!(shown(&session, "tip"), "Pause||c|640|500|false");
}

/// A control near the top of the screen shows its tooltip below itself.
#[test]
fn a_tooltip_near_the_top_shows_below() {
    let mut session = session();
    rest_on(&mut session, tip("Speed: Fast", 600.0, 10.0, 80.0, 30.0));
    assert_eq!(shown(&session, "tip"), "Speed|Fast|c|640|40|true");
}

/// A control near a side of the screen anchors its tooltip at its edge on that side, so the plate stays on screen.
#[test]
fn a_tooltip_near_a_side_aligns_with_that_edge() {
    let mut session = session();
    rest_on(&mut session, tip("Left", 20.0, 500.0, 40.0, 20.0));
    assert_eq!(shown(&session, "tip"), "Left||l|20|500|false");
    rest_on(&mut session, tip("Right", 1200.0, 500.0, 60.0, 20.0));
    assert_eq!(shown(&session, "tip"), "Right||r|1260|500|false");
}

/// The screen's width is counted in logical pixels: on a 2x screen the right edge is half as far.
#[test]
fn the_tooltip_edge_follows_the_scale() {
    let mut session = UiSession::new(Mock::default(), themes(), SCREEN, 2.0);
    rest_on(&mut session, tip("Near", 500.0, 500.0, 40.0, 20.0));
    assert_eq!(shown(&session, "tip"), "Near||r|540|500|false");
    session.resize(SCREEN, 1.0);
    assert_eq!((session.backend().size, session.backend().scale), (SCREEN, 1.0));
    session.input(&UiInput::PointerLeave);
    rest_on(&mut session, tip("Near", 500.0, 500.0, 40.0, 20.0));
    assert_eq!(shown(&session, "tip"), "Near||c|520|500|false");
}

/// A scale of zero or less (a host's bad first frame) cannot divide by zero: the size still reaches the backend
/// unchanged and a tooltip still shows.
#[test]
fn a_degenerate_scale_does_not_break_the_session() {
    for scale in [0.0, -1.0] {
        let mut session = UiSession::new(Mock::default(), themes(), SCREEN, scale);
        assert_eq!(session.backend().scale, scale);
        rest_on(&mut session, tip("Far", 1200.0, 500.0, 60.0, 20.0));
        assert_eq!(shown(&session, "tip"), "Far||c|1230|500|false", "scale {scale}");
    }
}

/// A press takes the tooltip away, and it stays away while the pointer stays on the same control; another control
/// starts a new pause.
#[test]
fn a_press_dismisses_the_tooltip_until_another_control() {
    let mut session = session();
    rest_on(&mut session, tip("Budget", 600.0, 500.0, 80.0, 20.0));
    let renders = session.renders();
    session.input(&down(640.0, 510.0));
    assert_eq!(shown(&session, "tip"), "|||||");
    assert_eq!(session.renders(), renders + 1);
    assert!(!session.tick(1.0));
    session.input(&UiInput::PointerMove { x: 641.0, y: 510.0 });
    assert!(!session.tick(1.0), "the same control keeps its tooltip away");
    assert_eq!(shown(&session, "tip"), "|||||");
    rest_on(&mut session, tip("Zones", 600.0, 400.0, 80.0, 20.0));
    assert_eq!(shown(&session, "tip"), "Zones||c|640|400|false");
}

/// Leaving the window hides the tooltip at once.
#[test]
fn leaving_the_window_hides_the_tooltip() {
    let mut session = session();
    rest_on(&mut session, tip("Budget", 600.0, 500.0, 80.0, 20.0));
    session.input(&UiInput::PointerLeave);
    assert_eq!(shown(&session, "tip"), "|||||");
    assert!(!session.tick(1.0), "the pause starts again only on a control");
}

/// Moving off every control hides the tooltip; a release over another control starts that one's pause.
#[test]
fn moving_off_the_control_hides_the_tooltip() {
    let mut session = session();
    rest_on(&mut session, tip("Budget", 600.0, 500.0, 80.0, 20.0));
    session.backend_mut().hover = None;
    session.input(&UiInput::PointerMove { x: 5.0, y: 5.0 });
    assert_eq!(shown(&session, "tip"), "|||||");
    session.backend_mut().hover = tip("Zones", 600.0, 400.0, 80.0, 20.0);
    session.input(&up(640.0, 410.0));
    assert!(session.tick(0.5));
    assert_eq!(shown(&session, "tip"), "Zones||c|640|400|false");
}

// ---------------------------------------------------------------------------------------------------------------
// Paint, queries, clicks by selector.

/// The session paints only when the backend's picture is out of date: a frame with no change uploads nothing.
#[test]
fn painting_follows_what_changed() {
    let small = Size { width: 8, height: 4 };
    let mut session = UiSession::new(Mock::default(), themes(), small, 1.0);
    let mut layer = UiLayer::default();
    assert!(session.backend().needs_paint());
    assert!(session.paint(&mut layer));
    assert_eq!((layer.width, layer.height, layer.pixels.len()), (8, 4, 8 * 4 * 4));
    assert_eq!(layer.damage, Some([0, 0, 8, 4]));
    assert!(!session.paint(&mut layer));
    session.set_state(&UiStateSnapshot::default());
    assert!(!session.backend().needs_paint());
    session.set_state(&UiStateSnapshot { speed: 1, ..UiStateSnapshot::default() });
    assert!(session.paint(&mut layer));
}

/// Hit tests, queries and view regions are the backend's answers, unchanged.
#[test]
fn hit_tests_queries_and_regions_are_the_backends() {
    let mut session = session();
    let go = QueryNode {
        tag: "button".into(),
        id: "go".into(),
        rect: Rect { x: 100.0, y: 100.0, width: 50.0, height: 20.0 },
        ..QueryNode::default()
    };
    let minimap = Region { name: "minimap".into(), rect: Rect { x: 0.0, y: 0.0, width: 200.0, height: 200.0 } };
    session.backend_mut().nodes.push(go.clone());
    session.backend_mut().regions.push(minimap.clone());
    assert_eq!(session.hit_test(110.0, 110.0), Disposition::Consumed);
    assert_eq!(session.hit_test(150.0, 110.0), Disposition::PassToGame, "the right edge is outside");
    assert_eq!(session.query("#go"), [go]);
    assert!(session.query("#missing").is_empty());
    assert_eq!(session.view_regions(), [minimap]);
    assert!(session.backend_mut().backdrop_regions().is_empty());
    assert!(session.backend().inputs.is_empty(), "nothing of this is an input");
}

/// A click by selector moves to the element's middle, presses and releases there, and returns the calls of the
/// release: what a player's click would do.
#[test]
fn a_click_by_selector_presses_the_middle_of_the_first_match() {
    let mut session = session();
    let rect = Rect { x: 100.0, y: 100.0, width: 50.0, height: 20.0 };
    session.backend_mut().nodes.push(QueryNode { id: "go".into(), rect, ..QueryNode::default() });
    session.backend_mut().nodes.push(QueryNode { id: "go".into(), rect: Rect::default(), ..QueryNode::default() });
    session.backend_mut().script.extend([
        InputResult::consumed(),
        InputResult::consumed(),
        clicked(vec![UiAction::Call(UiCall::CameraZoom(1)), set("panel", json!("zoomed"))]),
    ]);
    let calls = session.click("#go").expect("a match");
    assert_eq!(calls, [UiCall::CameraZoom(1)]);
    assert_eq!(
        session.backend().inputs,
        [UiInput::PointerMove { x: 125.0, y: 110.0 }, down(125.0, 110.0), up(125.0, 110.0)]
    );
    assert_eq!(shown(&session, "panel"), "zoomed");
}

/// A click on a selector that matches nothing is `None`, and no event is sent.
#[test]
fn a_click_on_nothing_is_none() {
    let mut session = session();
    assert_eq!(session.click("#nothing"), None);
    assert!(session.backend().inputs.is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// The backend contract's own types.

/// A rectangle holds its top and left edges but not its bottom and right ones, so two boxes side by side never
/// both claim a point.
#[test]
fn a_rect_is_half_open() {
    let rect = Rect { x: 10.0, y: 20.0, width: 30.0, height: 40.0 };
    assert!(rect.contains(10.0, 20.0));
    assert!(rect.contains(39.9, 59.9));
    assert!(!rect.contains(40.0, 30.0));
    assert!(!rect.contains(20.0, 60.0));
    assert!(!rect.contains(9.9, 30.0));
    assert!(!rect.contains(20.0, 19.9));
    assert!(!Rect::default().contains(0.0, 0.0), "an empty box holds nothing");
    assert_eq!(rect.center(), (25.0, 40.0));
}

/// Every pointer and gesture event has a position; keys and leaving the window have none.
#[test]
fn every_positioned_event_reports_its_position() {
    let at = (3.0, 4.0);
    for input in [
        UiInput::PointerMove { x: 3.0, y: 4.0 },
        down(3.0, 4.0),
        UiInput::PointerUp { x: 3.0, y: 4.0, button: PointerButton::Middle },
        UiInput::Wheel { x: 3.0, y: 4.0, dx: 1.0, dy: 2.0 },
        UiInput::Pinch { x: 3.0, y: 4.0, scale: 0.5 },
        UiInput::Rotate { x: 3.0, y: 4.0, radians: 1.0 },
        UiInput::Pan { x: 3.0, y: 4.0, dx: 1.0, dy: 1.0 },
    ] {
        assert_eq!(input.position(), Some(at), "{input:?}");
    }
    for input in [UiInput::PointerLeave, UiInput::Char('a'), UiInput::Key(UiKey::Enter)] {
        assert_eq!(input.position(), None, "{input:?}");
    }
}

/// The two plain answers to an event carry no actions.
#[test]
fn the_plain_input_results_carry_no_actions() {
    assert_eq!(InputResult::pass(), InputResult { disposition: Disposition::PassToGame, actions: Vec::new() });
    assert_eq!(InputResult::consumed(), InputResult { disposition: Disposition::Consumed, actions: Vec::new() });
    assert_eq!(UiLayer::default(), UiLayer { width: 0, height: 0, pixels: Vec::new(), damage: None });
}

/// An engine that implements only the required methods has no pictures, anchors, carets or tooltips: each
/// optional method answers "none" and changes nothing.
#[test]
fn the_optional_backend_methods_default_to_nothing() {
    let mut bare = Bare::default();
    let asset = ThemeAsset { path: "tex/a.png".into(), bytes: Arc::new(vec![0]) };
    bare.set_assets(&[asset]);
    assert_eq!(bare.anchor_at(1.0, 1.0), None);
    assert_eq!(bare.caret_at(1.0, 1.0), None);
    assert!(!bare.show_caret(true));
    assert!(!bare.show_caret(false));
    assert_eq!(bare.hover_tip(), None);
    assert!(!bare.needs_paint());
    assert_eq!(bare.hit_test(0.0, 0.0), Disposition::PassToGame);
}
