//! The tutorial window, `toasts` and the mods' toolbar and panels (`modToolbar`, `modPanels`, `mods`, `mod.action`).
//!
//! - The tutorial's instruction window is read from the tutorial itself, which makes no panel window while the HUD
//!   is up ([`TutorialUIWinProc::hosted_panel`]): the title and paragraphs come from the instruction text it
//!   shows, the answers are the panel's buttons its directives leave shown and enabled, and `tutorial.answer`
//!   presses the button through the tutorial ([`TutorialUIWinProc::press`]).
//! - `toasts` are the messages the mods ask to show; each stays for the seconds the mod asked.
//! - `modToolbar`, `modPanels` and `mods` mirror what the running mods registered; `mod.action` sends a click back
//!   to the mod that owns the element.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use av_advisors::tutorial_ui_win_proc::{HostedPanel, K_TUTORIAL_ADDR, PanelButton, TutorialUIWinProc};
use av_iface::prelude::ctx;
use av_mods::{Owned, TabWidgets};
use av_win::html_doc::HTMLDocument;
use av_win::html_doc::elements::{ElementData, HTMLElement, obj};
use av_win::html_doc::env::GameHtmlEnv;
use avenue_mod_api::ui::{HudSpec, PanelSpec, ToolbarButtonSpec, UiWidget};
use avenue_mod_api::{SettingValue, UiActionEvent};
use avenue_ui::state::{ModButton, ModPanel, QueryRow, Toast, TutorialParagraph, TutorialState, Value};
use avenue_ui::{UiCall, UiStateSnapshot};

use crate::view3_d_win::View3DWin;

// ---- Pure conversions -----------------------------------------------------------------------------------------------

/// One block of text of an HTML document: a paragraph, a heading or a line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Block {
    text: String,
    heading: bool,
}

/// Whether an element starts and ends a block of text of its own.
fn breaks_block(obj_type: i32) -> bool {
    matches!(
        obj_type,
        obj::HEADING
            | obj::P
            | obj::BR
            | obj::DIV
            | obj::LIST_ITEM
            | obj::BLOCKQUOTE
            | obj::TR
            | obj::TABLE
            | obj::DT
            | obj::DD
            | obj::HR
    )
}

/// Collects the text of an element tree as blocks: runs of text broken at paragraphs, headings and line breaks,
/// whitespace squeezed, empty blocks left out.
fn blocks_of(root: &HTMLElement) -> Vec<Block> {
    fn flush(current: &mut String, heading: bool, out: &mut Vec<Block>) {
        let text = current.split_whitespace().collect::<Vec<_>>().join(" ");
        current.clear();
        if !text.is_empty() {
            out.push(Block { text, heading });
        }
    }
    fn walk(e: &HTMLElement, heading: bool, current: &mut String, out: &mut Vec<Block>) {
        let breaks = breaks_block(e.obj_type);
        let heading_here = heading || e.obj_type == obj::HEADING;
        if breaks {
            flush(current, heading, out);
        }
        if let ElementData::Text(t) = &e.data {
            current.push_str(&String::from_utf8_lossy(&t.text));
        }
        for child in &e.children {
            walk(child, heading_here, current, out);
        }
        if breaks {
            flush(current, heading_here, out);
        }
    }
    let mut out = Vec::new();
    let mut current = String::new();
    walk(root, false, &mut current, &mut out);
    flush(&mut current, false, &mut out);
    out
}

/// The text an HTML window shows, one entry per paragraph, heading or line; nothing before it has a document.
pub(super) fn document_lines(html: &av_win::html::WinHTML) -> Vec<String> {
    let Some(doc) = html.doc() else { return Vec::new() };
    let doc = doc.borrow();
    doc.body.as_ref().map(blocks_of).unwrap_or_default().into_iter().map(|b| b.text).collect()
}

/// What the HUD shows of the instruction text: the title (a heading, or a short first line over more text) and the
/// paragraphs after it, headings set in bold.
fn tutorial_text(blocks: Vec<Block>) -> (String, Vec<TutorialParagraph>) {
    let mut blocks = blocks.into_iter().peekable();
    let more_than_one = blocks.len() > 1;
    let title = match blocks.peek() {
        Some(first) if first.heading || (first.text.chars().count() <= 60 && more_than_one) => {
            blocks.next().map(|b| b.text)
        }
        _ => None,
    };
    let paragraphs = blocks.map(|b| TutorialParagraph { text: b.text, bold: b.heading }).collect();
    (title.unwrap_or_default(), paragraphs)
}

/// The blocks of text of an instruction text, parsed as the panel's HTML window parses it.
fn text_blocks(text: &str) -> Vec<Block> {
    let mut doc = HTMLDocument::with_env(Rc::new(GameHtmlEnv::new(Rc::new(RefCell::new(Vec::new())))));
    doc.init(K_TUTORIAL_ADDR.as_bytes());
    if !doc.parse_sgml_elements(text.as_bytes()) {
        return Vec::new();
    }
    doc.body.as_ref().map(blocks_of).unwrap_or_default()
}

/// The answers the panel offers, as the HUD shows them: the buttons the instruction text leaves shown and enabled,
/// with a label. The panel puts the affirmative button left, the HUD puts it last, so they come right to left.
/// Returns the labels and the id of the button behind each.
fn panel_answers(buttons: &[PanelButton]) -> (Vec<String>, Vec<u32>) {
    buttons
        .iter()
        .rev()
        .filter(|b| b.visible && b.enabled && !b.label.is_empty())
        .map(|b| (b.label.clone(), b.id))
        .unzip()
}

/// What the HUD shows of the tutorial's panel.
fn tutorial_state(panel: &HostedPanel) -> (TutorialState, Vec<u32>) {
    let (title, paragraphs) = tutorial_text(text_blocks(&panel.text));
    let (buttons, ids) = panel_answers(&panel.buttons);
    (TutorialState { title, paragraphs, buttons }, ids)
}

/// The rows a panel's or HUD element's controls make: labels, toggles and sliders; buttons and separators have no
/// row (a row has no way to click).
fn widget_rows(widgets: &[UiWidget], out: &mut Vec<QueryRow>) {
    for widget in widgets {
        match widget {
            UiWidget::Label { text, .. } => out.push(QueryRow { label: text.clone(), ..QueryRow::default() }),
            UiWidget::Toggle { label, value, .. } => out.push(QueryRow {
                label: label.clone(),
                value: if *value { "On" } else { "Off" }.to_owned(),
                ..QueryRow::default()
            }),
            UiWidget::Slider { label, min, max, value, .. } => out.push(QueryRow {
                label: label.clone(),
                value: format!("{value:.1}"),
                level: (max > min).then(|| ((value - min) / (max - min)).clamp(0.0, 1.0)),
                ..QueryRow::default()
            }),
            UiWidget::Row(inner) => widget_rows(inner, out),
            UiWidget::Table { columns, rows, .. } => {
                out.extend(
                    crate::mod_world::table_lines(columns, rows)
                        .into_iter()
                        .map(|line| QueryRow { label: line, ..QueryRow::default() }),
                );
            }
            UiWidget::Progress { label, value, .. } => out.push(QueryRow {
                label: label.clone(),
                value: crate::mod_world::readout(widget).map(|(_, text)| text).unwrap_or_default(),
                level: Some(value.clamp(0.0, 1.0)),
                ..QueryRow::default()
            }),
            UiWidget::TextInput { .. } | UiWidget::Choice { .. } | UiWidget::Icon { .. } | UiWidget::Swatch { .. } => {
                if let Some((label, value)) = crate::mod_world::readout(widget) {
                    out.push(QueryRow { label, value, ..QueryRow::default() });
                }
            }
            UiWidget::Button { .. } | UiWidget::Separator => {}
        }
    }
}

/// A mod's panel as the HUD shows it: all its tabs' rows in one list, each tab's own widgets first, then the ones the
/// mod added to that tab (`UiCommand::SetWidgets`; `extra` may hold other panels' and mods', which are left out).
fn mod_panel(owner: &str, spec: &PanelSpec, extra: &[Owned<TabWidgets>]) -> ModPanel {
    let mut rows = Vec::new();
    for tab in &spec.tabs {
        widget_rows(&tab.widgets, &mut rows);
        for added in
            extra.iter().filter(|e| e.owner.as_str() == owner && e.spec.panel_id == spec.id && e.spec.tab_id == tab.id)
        {
            widget_rows(&added.spec.widgets, &mut rows);
        }
    }
    ModPanel { mod_id: owner.to_owned(), id: spec.id.clone(), title: spec.title.clone(), open: spec.open, rows }
}

/// A mod's toolbar button as the HUD shows it.
fn mod_button(owner: &str, spec: &ToolbarButtonSpec) -> ModButton {
    ModButton {
        mod_id: owner.to_owned(),
        action: spec.id.clone(),
        label: spec.label.clone(),
        tooltip: spec.tooltip.clone(),
        icon: String::new(),
        active: false,
    }
}

/// What a mod publishes of its always-on HUD elements: `{ "huds": [{ "id", "anchor", "rows": [{ "label", "value" }] }] }`.
fn mod_public_data(huds: &[&HudSpec]) -> Value {
    let object = |pairs: Vec<(&str, Value)>| Value::from_iter(pairs);
    let list: Vec<Value> = huds
        .iter()
        .map(|hud| {
            let mut rows = Vec::new();
            widget_rows(&hud.widgets, &mut rows);
            let rows: Vec<Value> = rows
                .into_iter()
                .map(|r| object(vec![("label", Value::from(r.label)), ("value", Value::from(r.value))]))
                .collect();
            object(vec![
                ("id", Value::from(hud.id.as_str())),
                ("anchor", Value::from(format!("{:?}", hud.anchor))),
                ("rows", Value::Array(rows)),
            ])
        })
        .collect();
    object(vec![("huds", Value::Array(list))])
}

/// The event a mod gets for a click: the element's stable number and id, and the control's new value (a toggle's
/// boolean, a slider's number, a word), none for a button.
fn action_event(action: &str, payload: &Value) -> UiActionEvent {
    let value = match payload {
        Value::Bool(on) => Some(SettingValue::Bool(*on)),
        Value::Number(n) => n.as_f64().map(SettingValue::Float),
        Value::String(s) => Some(SettingValue::Text(s.clone())),
        _ => None,
    };
    UiActionEvent {
        action: avenue_mod_api::ui::action_id(action),
        id: action.to_owned(),
        value,
        scope: crate::mod_world::current_scope(),
    }
}

/// Messages on screen: each lives for the seconds its mod asked.
#[derive(Default)]
struct ToastQueue {
    next_id: u64,
    live: Vec<(f64, Toast)>,
}

impl ToastQueue {
    /// Puts a message up at `now` (seconds) for `seconds`.
    fn push(&mut self, now: f64, text: &str, seconds: f32) {
        self.next_id += 1;
        let toast = Toast { id: format!("mod-{}", self.next_id), kind: "info".to_owned(), text: text.to_owned() };
        self.live.push((now + f64::from(seconds), toast));
    }

    /// The messages still up at `now`; the expired ones are dropped.
    fn current(&mut self, now: f64) -> Vec<Toast> {
        self.live.retain(|(until, _)| *until > now);
        self.live.iter().map(|(_, t)| t.clone()).collect()
    }
}

// ---- State kept between frames ---------------------------------------------------------------------------------------

/// The tutorial the HUD shows: the panel it was read from, what the HUD shows of it and the button each answer
/// presses.
struct ShownTutorial {
    panel: HostedPanel,
    state: TutorialState,
    ids: Vec<u32>,
}

/// What the mods' UI looked like when last read.
#[derive(Default)]
struct ModsView {
    revision: Option<u64>,
    toolbar: Vec<ModButton>,
    panels: Vec<ModPanel>,
    data: std::collections::BTreeMap<String, Value>,
}

thread_local! {
    static FRAME: Cell<u32> = const { Cell::new(0) };
    static TUTORIAL: RefCell<Option<ShownTutorial>> = const { RefCell::new(None) };
    static TOASTS: RefCell<ToastQueue> = RefCell::new(ToastQueue::default());
    static MODS: RefCell<ModsView> = RefCell::new(ModsView::default());
    static CLOCK: Instant = Instant::now();
}

/// Seconds since the first call: the toasts' clock.
fn now() -> f64 {
    CLOCK.with(|start| start.elapsed().as_secs_f64())
}

/// Fills this area's fields of the HUD's state. Runs every frame: keep it cheap.
pub(super) fn read(_view: &View3DWin, snap: &mut UiStateSnapshot) {
    let frame = FRAME.get();
    FRAME.set(frame.wrapping_add(1));
    read_tutorial();
    snap.tutorial = TUTORIAL.with_borrow(|t| t.as_ref().map(|t| t.state.clone()));
    read_mods(snap);
    let at = now();
    snap.toasts = TOASTS.with_borrow_mut(|queue| {
        for toast in crate::mod_world::take_hud_toasts() {
            queue.push(at, &toast.text, toast.seconds);
        }
        queue.current(at)
    });
}

/// The mods' toolbar, panels and public data, read again only when the mods' UI changed.
/// `pub(crate)` so the mod command evidence (`mod_world::tests_live_commands`) reads what the HUD is given.
pub(crate) fn read_mods(snap: &mut UiStateSnapshot) {
    let Some(revision) = av_mods::site::with_mods(|mods| {
        let ui = mods.ui_state();
        let revision = ui.revision();
        if MODS.with_borrow(|m| m.revision) != Some(revision) {
            let mut view = ModsView { revision: Some(revision), ..ModsView::default() };
            view.toolbar = ui.toolbar_buttons().iter().map(|b| mod_button(b.owner.as_str(), &b.spec)).collect();
            view.panels =
                ui.panels().iter().map(|p| mod_panel(p.owner.as_str(), &p.spec, ui.extra_widgets())).collect();
            let mut owners: Vec<&str> = ui.huds().iter().map(|h| h.owner.as_str()).collect();
            owners.dedup();
            for owner in owners {
                let huds: Vec<&HudSpec> =
                    ui.huds().iter().filter(|h| h.owner.as_str() == owner).map(|h| &h.spec).collect();
                view.data.insert(owner.to_owned(), mod_public_data(&huds));
            }
            MODS.set(view);
        }
        revision
    }) else {
        MODS.set(ModsView::default());
        return;
    };
    MODS.with_borrow(|m| {
        debug_assert_eq!(m.revision, Some(revision));
        snap.mod_toolbar.clone_from(&m.toolbar);
        snap.mod_panels.clone_from(&m.panels);
        snap.mods.clone_from(&m.data);
    });
}

/// The tutorial's panel while a tutorial runs: its text and buttons go to the HUD, read again when they change.
fn read_tutorial() {
    let in_tutorial =
        ctx().try_city().and_then(|city| city.get_tutorial_system()).is_some_and(|tutorial| tutorial.is_tutorial());
    let panel = in_tutorial.then(tutorial_proc).flatten().and_then(|proc_| proc_.hosted_panel());
    let Some(panel) = panel else {
        TUTORIAL.set(None);
        return;
    };
    if TUTORIAL.with_borrow(|t| t.as_ref().is_some_and(|t| t.panel == panel)) {
        return;
    }
    let (state, ids) = tutorial_state(&panel);
    TUTORIAL.set(Some(ShownTutorial { panel, state, ids }));
}

/// The tutorial's own window procedure, which runs the panel.
fn tutorial_proc() -> Option<Rc<TutorialUIWinProc>> {
    av_advisors::tutorial_system::instance()?.ui.borrow().clone()
}

// ---- Calls -----------------------------------------------------------------------------------------------------------

/// Runs this area's calls in the game; false when the call is not one of them.
pub(super) fn run(_view: &View3DWin, call: &UiCall) -> bool {
    match call {
        UiCall::TutorialAnswer(index) => tutorial_answer(usize::from(*index)),
        UiCall::ModAction { mod_id, action, payload } => mod_action(mod_id, action, payload),
        _ => false,
    }
}

/// Presses the panel's button behind the HUD's answer `index`, through the tutorial.
pub(super) fn tutorial_answer(index: usize) -> bool {
    let id = TUTORIAL.with_borrow(|t| t.as_ref().and_then(|t| t.ids.get(index).copied()));
    let pressed = id.zip(tutorial_proc()).is_some_and(|(id, proc_)| proc_.press(id));
    if !pressed {
        crate::log_line!("avenue: html ui: tutorial.answer({index}): the tutorial has no such answer now");
    }
    true
}

/// Hands a click on a mod's element to the mod that registered it.
pub(super) fn mod_action(mod_id: &str, action: &str, payload: &Value) -> bool {
    let mut event = action_event(action, payload);
    let ran = av_mods::site::with_session(|mods, world, out| mods.ui_action_to(world, mod_id, &mut event, out));
    if ran != Some(true) {
        crate::log_line!(
            "avenue: html ui: mod.action({mod_id}, {action}): the mod is not running or does not take actions"
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use av_win::html_doc::elements::TextSegment;
    use avenue_mod_api::ui::{HudAnchor, TabSpec};

    use super::*;

    fn text(s: &str) -> HTMLElement {
        let mut e = HTMLElement::new(obj::TEXT);
        e.data = ElementData::Text(TextSegment { text: s.as_bytes().to_vec(), ..TextSegment::default() });
        e
    }

    fn block(obj_type: i32, children: Vec<HTMLElement>) -> HTMLElement {
        let mut e = HTMLElement::container(obj_type);
        e.children = children;
        e
    }

    fn button(id: u32, label: &str, visible: bool, enabled: bool) -> PanelButton {
        PanelButton { id, label: label.to_owned(), visible, enabled, href: String::new() }
    }

    /// The tutorial's instruction text is HTML with the panel's directives in comments: the HUD reads the text as
    /// the panel's window parses it, the heading as the title and the rest as paragraphs, and offers the buttons the
    /// directives leave shown and enabled, right to left.
    #[test]
    fn the_panel_becomes_the_tutorial_card() {
        let panel = HostedPanel {
            text: "<html><body><!-- legacy id=0xca8d8595 winflag_visible=yes --><h3>So You Want a Big, Rich City</h3>\
                   <p>This tutorial assumes that you know how.</p><h3>Click Continue to Begin.</h3></body></html>"
                .into(),
            buttons: vec![
                button(0xca8d_8595, "Continue", true, true),
                button(0x4a38_3da6, "Exit Tutorial", true, true),
                button(7, "Hidden", false, true),
                button(8, "Disabled", true, false),
            ],
        };
        let (state, ids) = tutorial_state(&panel);
        assert_eq!(state.title, "So You Want a Big, Rich City");
        let paragraphs: Vec<(&str, bool)> = state.paragraphs.iter().map(|p| (p.text.as_str(), p.bold)).collect();
        assert_eq!(
            paragraphs,
            [("This tutorial assumes that you know how.", false), ("Click Continue to Begin.", true)]
        );
        assert_eq!(state.buttons, ["Exit Tutorial", "Continue"]);
        assert_eq!(ids, [0x4a38_3da6, 0xca8d_8595]);
    }

    /// The tutorial's document: a heading and paragraphs, with runs of text and line breaks inside. The heading
    /// becomes the title; whitespace is squeezed; the rest become paragraphs.
    #[test]
    fn a_document_becomes_a_title_and_paragraphs() {
        let body = block(
            obj::BODY,
            vec![
                block(obj::HEADING, vec![text("So You Want a\n  Big, Rich City")]),
                block(obj::P, vec![text("This tutorial assumes "), text("that you know how.")]),
                block(obj::P, vec![text("Exit this tutorial."), block(obj::BR, vec![]), text("Then select it.")]),
                block(obj::P, vec![text("   ")]),
            ],
        );
        let (title, paragraphs) = tutorial_text(blocks_of(&body));
        assert_eq!(title, "So You Want a Big, Rich City");
        let texts: Vec<&str> = paragraphs.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["This tutorial assumes that you know how.", "Exit this tutorial.", "Then select it."]);
        assert!(paragraphs.iter().all(|p| !p.bold));
    }

    /// Without a heading, a short first line over more text is the title; a lone paragraph is only text.
    #[test]
    fn a_short_first_line_is_the_title() {
        let two = vec![
            Block { text: "Step 2".into(), heading: false },
            Block { text: "Zone some land.".into(), heading: false },
        ];
        let (title, paragraphs) = tutorial_text(two);
        assert_eq!((title.as_str(), paragraphs.len()), ("Step 2", 1));
        let (title, paragraphs) = tutorial_text(vec![Block { text: "Zone some land.".into(), heading: false }]);
        assert_eq!((title.as_str(), paragraphs.len()), ("", 1));
        assert_eq!(tutorial_text(Vec::new()), (String::new(), Vec::new()));
    }

    /// A later heading is kept as a bold paragraph.
    #[test]
    fn later_headings_are_bold() {
        let blocks = vec![
            Block { text: "Title".into(), heading: true },
            Block { text: "Body".into(), heading: false },
            Block { text: "Note".into(), heading: true },
        ];
        let (_, paragraphs) = tutorial_text(blocks);
        assert_eq!(paragraphs.iter().map(|p| p.bold).collect::<Vec<_>>(), [false, true]);
    }

    fn widgets() -> Vec<UiWidget> {
        vec![
            UiWidget::Label { id: "l".into(), text: "Snap grid".into() },
            UiWidget::Toggle { id: "t".into(), label: "Snap".into(), value: true },
            UiWidget::Separator,
            UiWidget::Row(vec![
                UiWidget::Slider { id: "s".into(), label: "Size".into(), min: 0.0, max: 10.0, step: 1.0, value: 2.5 },
                UiWidget::Button { id: "b".into(), label: "Go".into() },
            ]),
        ]
    }

    /// A panel's labels, toggles and sliders become rows in tab order; buttons and separators make none.
    #[test]
    fn a_mod_panel_becomes_rows() {
        let spec = PanelSpec {
            id: "main".into(),
            title: "Road tools".into(),
            tabs: vec![TabSpec { id: "a".into(), title: "A".into(), widgets: widgets() }],
            width: 300,
            height: 200,
            open: true,
        };
        let panel = mod_panel("road_zone_qol", &spec, &[]);
        assert_eq!((panel.mod_id.as_str(), panel.id.as_str(), panel.open), ("road_zone_qol", "main", true));
        let rows: Vec<(&str, &str)> = panel.rows.iter().map(|r| (r.label.as_str(), r.value.as_str())).collect();
        assert_eq!(rows, [("Snap grid", ""), ("Snap", "On"), ("Size", "2.5")]);
        assert_eq!(panel.rows[2].level, Some(0.25));
    }

    /// A toolbar button keeps the id the mod gave it as its action and its tooltip, and a mod's HUD elements are its
    /// public data.
    #[test]
    fn toolbar_buttons_and_public_data() {
        let spec = ToolbarButtonSpec {
            id: "snap".into(),
            label: "Snap".into(),
            tooltip: "Snap to grid".into(),
            icon_tgi: None,
        };
        let button = mod_button("road_zone_qol", &spec);
        assert_eq!((button.action.as_str(), button.label.as_str()), ("snap", "Snap"));
        assert_eq!(button.tooltip, "Snap to grid", "the key's tooltip says what it does");
        assert_eq!(button.mod_id, "road_zone_qol");
        let hud = HudSpec { id: "readout".into(), anchor: HudAnchor::TopRight, widgets: widgets() };
        let data = mod_public_data(&[&hud]);
        assert_eq!(data["huds"][0]["id"], "readout");
        assert_eq!(data["huds"][0]["anchor"], "TopRight");
        assert_eq!(data["huds"][0]["rows"].as_array().map(Vec::len), Some(3));
    }

    /// A click reaches the mod with the element's stable number and the control's new value.
    #[test]
    fn a_click_becomes_a_ui_action() {
        let button = action_event("snap", &Value::Null);
        assert_eq!((button.id.as_str(), button.value.clone()), ("snap", None));
        assert_eq!(button.action, avenue_mod_api::ui::action_id("snap"));
        assert_eq!(action_event("p/t", &Value::Bool(true)).value, Some(SettingValue::Bool(true)));
        assert_eq!(action_event("p/s", &Value::from(2.5)).value, Some(SettingValue::Float(2.5)));
        assert_eq!(action_event("p/c", &Value::from("fast")).value, Some(SettingValue::Text("fast".into())));
    }

    /// A toast stays up for the seconds its mod asked and then goes; each has its own id.
    #[test]
    fn toasts_expire() {
        let mut queue = ToastQueue::default();
        queue.push(100.0, "Saved", 2.0);
        queue.push(101.0, "Loaded", 5.0);
        let ids: Vec<String> = queue.current(101.5).into_iter().map(|t| t.id).collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        let left = queue.current(102.5);
        assert_eq!(left.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["Loaded"]);
        assert!(queue.current(110.0).is_empty());
    }
}
