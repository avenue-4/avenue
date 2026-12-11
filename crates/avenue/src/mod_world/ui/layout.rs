//! This exists only in Avenue: the mods' in-game UI laid out as UI scripts (the original's `<LEGACY ...>` format),
//! so the game's own UI script service builds it from the same controls as every retail window, as the Mods screen
//! does
//! (`av_ui::mods_screen::layout`): transparent `WinText` labels in the dialogs' font styles and colour, the retail
//! push button and checkbox, 1-pixel `WinFlatRect` rules.
//!
//! Nothing here touches a window: each function turns what the mods registered into a [`Built`] (the script, its
//! size, and for every control that does something its area and the [`UiInput`] a click on it means), which
//! `super` hands to the script service. No original function matches this layer (the original has no mods).

use std::fmt::Write;

use av_mods::{ModId, Owned, UiInput};
use av_ui::mods_screen::layout::{caption, font, retail_button_script};
use avenue_mod_api::ui::{PanelSpec, ToolbarButtonSpec, UiWidget};

/// Window IDs: `BASE | n` for a control that does something, `BASE | STATIC | n` for a text or a rule,
/// [`CONTENT`] for the panel every control is a child of (port-only, inside the mod UI's own windows).
pub(super) const BASE: u32 = 0x6d75_0000;
const STATIC: u32 = 0x8000;
/// The first control of every script: the filled rectangle the others are children of.
pub(super) const CONTENT: u32 = BASE | 0xe000;

/// The fill of the retail option dialogs' panels, their text and rule colour, and the fainter rule between rows
/// (the same palette as the Mods screen).
const FILL: (u8, u8, u8) = (214, 222, 232);
const INK: (u8, u8, u8) = (63, 73, 103);
const FAINT: (u8, u8, u8) = (156, 178, 194);
/// The retail checkbox (Play Options'): a 16x16 `WinBtn` with `style=radiocheck` and this image strip.
const CHECKBOX_IMAGE: &str = "{1abe787d,14416245}";
const CHECKBOX: i32 = 16;

/// A panel's side margin and the gap between two controls side by side.
const PAD: i32 = 10;
const GAP: i32 = 6;
/// The gap between two widgets one under the other.
const VGAP: i32 = 4;
/// The title line (the header font) with the close button at its right, over a rule.
const TITLE_H: i32 = 34;
const CLOSE_W: i32 = 26;
const CLOSE_H: i32 = 22;
/// The tab buttons, and the bar under the tab that shows.
const TAB_H: i32 = 24;
const TAB_BAR_H: i32 = 2;
/// One line of a label (the body font) and the most lines a label wraps to.
const LINE_H: i32 = 17;
const LABEL_LINES_MAX: i32 = 4;
const BUTTON_H: i32 = 26;
const TOGGLE_H: i32 = 22;
const SLIDER_H: i32 = 26;
const SEPARATOR_H: i32 = 7;
/// A slider's `-` and `+` buttons and the value between them.
const STEP_W: i32 = 26;
const STEP_VALUE_W: i32 = 64;
/// The narrowest panel that still holds its title and close button.
pub(super) const MIN_PANEL_W: i32 = 160;
/// The toolbar strip: its margin, and the width range of one button.
const STRIP_PAD: i32 = 4;
const STRIP_BUTTON_W: std::ops::RangeInclusive<i32> = 64..=220;
/// The toast banner: its margins, one line, and its width range.
const TOAST_PAD_X: i32 = 14;
const TOAST_PAD_Y: i32 = 6;
const TOAST_LINE_H: i32 = 20;
const TOAST_MIN_W: i32 = 160;
/// Twice the width of one character of the body font (`GenBodyMedium`, Arta 13, about 6.5 px), counted wide for
/// captions that must not clip, and of the header font (`GenHeader`, about 10 px).
const BODY_CHAR_X2: i32 = 14;
const HEADER_CHAR_X2: i32 = 20;

/// A control that does something: its window ID, its area inside the script's panel, and what a click on it means
/// to the mod that owns it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hit {
    pub cid: u32,
    pub area: [i32; 4],
    pub owner: ModId,
    pub input: UiInput,
}

/// One window of the mods' UI, ready for the UI script service.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Built {
    /// The script: the [`CONTENT`] panel at (0, 0) and every control as its child.
    pub script: String,
    pub width: i32,
    pub height: i32,
    pub hits: Vec<Hit>,
    /// The checkboxes and the state each one shows (set on the built buttons, as Play Options sets its own).
    pub checks: Vec<(u32, bool)>,
}

impl Built {
    /// The control at a point of the panel; `None` on its background, a text or a rule (the panel itself still
    /// takes the click: nothing under it sees it).
    #[cfg(test)]
    pub(super) fn hit_at(&self, x: i32, y: i32) -> Option<&Hit> {
        self.hits.iter().find(|hit| {
            let [l, t, r, b] = hit.area;
            (l..r).contains(&x) && (t..b).contains(&y)
        })
    }
}

/// `s` as a one-line caption of at most `px` pixels in a font of `char_x2 / 2` pixels a character, cut with an
/// ellipsis.
fn fit(s: &str, px: i32, char_x2: i32) -> String {
    let s = caption(s);
    let max = usize::try_from(px * 2 / char_x2).unwrap_or(0).max(4);
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max - 3).collect();
    format!("{}...", cut.trim_end())
}

/// The lines a label of `width` pixels wraps to.
fn label_lines(text: &str, width: i32) -> i32 {
    let per_line = (width * 2 / BODY_CHAR_X2).max(8);
    let chars = i32::try_from(caption(text).chars().count()).unwrap_or(i32::MAX);
    ((chars + per_line - 1) / per_line).clamp(1, LABEL_LINES_MAX)
}

/// A slider's value as the player reads it: whole when the slider moves in whole steps, two decimals otherwise.
fn slider_text(value: f32, step: f32) -> String {
    if step >= 1.0 && step.fract() == 0.0 && value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

/// The width of each of `n` cells side by side in `width`.
fn cell_width(width: i32, n: usize) -> i32 {
    let n = i32::try_from(n).unwrap_or(i32::MAX).max(1);
    ((width - (n - 1) * GAP) / n).max(1)
}

/// The height a widget takes in a column `width` wide.
fn widget_height(widget: &UiWidget, width: i32) -> i32 {
    match widget {
        UiWidget::Label { text, .. } => label_lines(text, width) * LINE_H + 2,
        UiWidget::Button { .. } => BUTTON_H,
        UiWidget::Toggle { .. } => TOGGLE_H,
        UiWidget::Slider { .. } => SLIDER_H,
        UiWidget::Separator => SEPARATOR_H,
        UiWidget::Row(children) => {
            let cell = cell_width(width, children.len());
            children.iter().map(|child| widget_height(child, cell)).max().unwrap_or(0)
        }
        UiWidget::TextInput { .. }
        | UiWidget::Choice { .. }
        | UiWidget::Progress { .. }
        | UiWidget::Icon { .. }
        | UiWidget::Swatch { .. } => TOGGLE_H,
        UiWidget::Table { columns, rows, .. } => {
            i32::try_from(rows.len() + usize::from(!columns.is_empty())).unwrap_or(i32::MAX).saturating_mul(LINE_H) + 2
        }
    }
}

/// The height of widgets one under the other.
fn column_height(widgets: &[UiWidget], width: i32) -> i32 {
    let gaps = i32::try_from(widgets.len().saturating_sub(1)).unwrap_or(0) * VGAP;
    widgets.iter().map(|widget| widget_height(widget, width)).sum::<i32>() + gaps
}

/// The height of a panel's head: the title line and its rule, then the tab strip when there is more than one tab.
fn head_height(tabs: usize) -> i32 {
    let strip = if tabs > 1 { TAB_H + TAB_BAR_H + GAP } else { 0 };
    TITLE_H + 1 + GAP + strip
}

fn rgb((r, g, b): (u8, u8, u8)) -> String {
    format!("({r},{g},{b})")
}

struct Writer {
    text: String,
    statics: u32,
    controls: u32,
    hits: Vec<Hit>,
    checks: Vec<(u32, bool)>,
}

impl Writer {
    /// Starts a script with its [`CONTENT`] panel: a filled rectangle outlined on every edge. `through` lets the
    /// mouse pass (a toast never takes a click from the city).
    fn open(width: i32, height: i32, through: bool) -> Writer {
        let (fill, ink) = (rgb(FILL), rgb(INK));
        let mouse = if through { " winflag_ignoremouse=yes" } else { "" };
        let text = format!(
            "<LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id={CONTENT:#010x} area=(0,0,{width},{height}) fillcolor={fill} winflag_visible=yes winflag_enabled=yes{mouse} style=all colorleft={ink} colortop={ink} colorright={ink} colorbottom={ink}>\n<CHILDREN>\n"
        );
        Writer { text, statics: 0, controls: 0, hits: Vec::new(), checks: Vec::new() }
    }

    fn close(mut self, width: i32, height: i32) -> Built {
        self.text.push_str("</CHILDREN>\n");
        Built { script: self.text, width, height, hits: self.hits, checks: self.checks }
    }

    fn static_id(&mut self) -> u32 {
        self.statics += 1;
        BASE | STATIC | (self.statics & 0x7fff)
    }

    /// The ID of the next control that does something, recorded with its area and meaning.
    fn control(&mut self, area: [i32; 4], owner: &ModId, input: UiInput) -> u32 {
        self.controls += 1;
        let cid = BASE | (self.controls & 0x7fff);
        self.hits.push(Hit { cid, area, owner: owner.clone(), input });
        cid
    }

    /// A label as the retail option dialogs write theirs: transparent, the dialog's text colour, not hit by the
    /// mouse. `s` is already a caption ([`fit`] or `caption`).
    fn label(&mut self, area: [i32; 4], s: &str, font: u32, align: &str, wrapped: bool) {
        let id = self.static_id();
        let (ink, wrapped) = (rgb(INK), if wrapped { "yes" } else { "no" });
        let [l, t, r, b] = area;
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinText iid=IGZWinText id={id:#010x} area=({l},{t},{r},{b}) caption=\"{s}\" font={font:#010x} align={align} wrapped={wrapped} opaque=no forecolor={ink} bkgcolor=(0,0,0) gutters=(2,2) winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=no winflag_ignoremouse=yes>"
        );
    }

    /// A filled rectangle the mouse passes through: a rule, the bar under the tab that shows.
    fn flat(&mut self, area: [i32; 4], color: (u8, u8, u8)) {
        let id = self.static_id();
        let fill = rgb(color);
        let [l, t, r, b] = area;
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id={id:#010x} area=({l},{t},{r},{b}) fillcolor={fill} winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_alphablend=no winflag_ignoremouse=yes colorleft=(0,0,0) colortop=(0,0,0) colorright=(0,0,0) colorbottom=(0,0,0)>"
        );
    }

    fn rule(&mut self, l: i32, r: i32, y: i32, color: (u8, u8, u8)) {
        self.flat([l, y, r, y + 1], color);
    }

    /// The retail push button with `s` cut to its width.
    fn button(&mut self, area: [i32; 4], s: &str, owner: &ModId, input: UiInput) {
        let cid = self.control(area, owner, input);
        let _ =
            writeln!(self.text, "  {}", retail_button_script(cid, area, &fit(s, area[2] - area[0] - 12, BODY_CHAR_X2)));
    }

    /// The retail checkbox at (x, y), showing `on`. Its caption names it but is not shown, as on Play Options, where
    /// the label is a text beside it.
    fn checkbox(&mut self, x: i32, y: i32, on: bool, owner: &ModId, input: UiInput) {
        let area = [x, y, x + CHECKBOX, y + CHECKBOX];
        let cid = self.control(area, owner, input);
        self.checks.push((cid, on));
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinBtn iid=IGZWinBtn id={cid:#010x} area=({x},{y},{},{}) winflag_visible=yes winflag_enabled=yes winflag_pbuff=yes winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=no fillcolor=(204,204,204) caption=\"Toggle\" image={CHECKBOX_IMAGE} toggle=off triggerondown=off showcaption=no fill=yes autosize=no wrapcaption=no shiftcaption=no style=radiocheck gutters=(0,0,0,0) align=center btnclicksnd={{ca4d1943,2a5c322b}}>",
            x + CHECKBOX,
            y + CHECKBOX
        );
    }

    /// One widget of `panel` in the cell `x0..x1` from `y` down.
    fn widget(&mut self, owner: &ModId, panel: &str, widget: &UiWidget, x0: i32, x1: i32, y: i32) {
        let at = |id: &str| (panel.to_owned(), id.to_owned());
        match widget {
            UiWidget::Label { text, .. } => {
                let lines = label_lines(text, x1 - x0);
                let area = [x0, y, x1, y + lines * LINE_H + 2];
                if lines > 1 {
                    self.label(area, &caption(text), font::BODY, "lefttop", true);
                } else {
                    self.label(area, &fit(text, x1 - x0, BODY_CHAR_X2), font::BODY, "lefttop", false);
                }
            }
            UiWidget::Button { id, label } => {
                let (panel, widget) = at(id);
                self.button([x0, y, x1, y + BUTTON_H], label, owner, UiInput::Button { panel, widget });
            }
            UiWidget::Toggle { id, label, value } => {
                let (panel, widget) = at(id);
                self.checkbox(x0, y + (TOGGLE_H - CHECKBOX) / 2, *value, owner, UiInput::Toggle { panel, widget });
                let text_l = x0 + CHECKBOX + GAP;
                if x1 > text_l {
                    let top = y + (TOGGLE_H - LINE_H) / 2;
                    let text = fit(label, x1 - text_l, BODY_CHAR_X2);
                    self.label([text_l, top, x1, top + LINE_H + 1], &text, font::BODY, "lefttop", false);
                }
            }
            UiWidget::Slider { id, label, step, value, .. } => {
                // The stepper group of the Mods screen's number settings, flush right: [-] value [+].
                let value_w = (x1 - x0 - 2 * STEP_W - 2 * VGAP - 60).clamp(24, STEP_VALUE_W);
                let step_l = (x1 - 2 * STEP_W - value_w - 2 * VGAP).max(x0);
                let top = y + (SLIDER_H - LINE_H) / 2;
                if step_l - GAP > x0 {
                    let text = fit(label, step_l - GAP - x0, BODY_CHAR_X2);
                    self.label([x0, top, step_l - GAP, top + LINE_H + 1], &text, font::BODY, "lefttop", false);
                }
                let moved = |steps| {
                    let (panel, widget) = at(id);
                    UiInput::Slider { panel, widget, steps }
                };
                self.button([step_l, y, step_l + STEP_W, y + SLIDER_H], "-", owner, moved(-1));
                let value_l = step_l + STEP_W + VGAP;
                let text = fit(&slider_text(*value, *step), value_w, BODY_CHAR_X2);
                self.label([value_l, top, value_l + value_w, top + LINE_H + 1], &text, font::BODY, "centertop", false);
                self.button([x1 - STEP_W, y, x1, y + SLIDER_H], "+", owner, moved(1));
            }
            UiWidget::Separator => self.rule(x0, x1, y + SEPARATOR_H / 2, FAINT),
            UiWidget::Row(children) => {
                let cell = cell_width(x1 - x0, children.len());
                let mut x = x0;
                for child in children {
                    self.widget(owner, panel, child, x, x + cell, y);
                    x += cell + GAP;
                }
            }
            UiWidget::Table { columns, rows, .. } => {
                let lines = crate::mod_world::table_lines(columns, rows);
                let lines = if columns.is_empty() { &lines[1..] } else { &lines[..] };
                let mut top = y;
                for line in lines {
                    self.label(
                        [x0, top, x1, top + LINE_H],
                        &fit(line, x1 - x0, BODY_CHAR_X2),
                        font::BODY,
                        "lefttop",
                        false,
                    );
                    top += LINE_H;
                }
            }
            read_only => {
                // A field with no control of its own: its label and what it holds on one line, a swatch led by its colour.
                let Some((label, value)) = crate::mod_world::readout(read_only) else { return };
                let mut text_l = x0;
                if let UiWidget::Swatch { rgba: [r, g, b, _], .. } = read_only {
                    let top = y + (TOGGLE_H - CHECKBOX) / 2;
                    self.flat([x0, top, x0 + CHECKBOX, top + CHECKBOX], (*r, *g, *b));
                    text_l = x0 + CHECKBOX + GAP;
                }
                let line = if value.is_empty() { label } else { format!("{label}: {value}") };
                let top = y + (TOGGLE_H - LINE_H) / 2;
                if x1 > text_l {
                    let text = fit(&line, x1 - text_l, BODY_CHAR_X2);
                    self.label([text_l, top, x1, top + LINE_H + 1], &text, font::BODY, "lefttop", false);
                }
            }
        }
    }
}

/// An open panel of `owner` inside `room` (width, height): the title with the close button, the tab strip when
/// the panel has more than one tab, and the widgets of the tab at `tab` one under the other.
///
/// The panel is as wide as the mod asked ([`MIN_PANEL_W`] at least) and as tall as it asked or as its tallest tab
/// needs, whichever is more, so no tab is cut and the panel keeps its size from tab to tab; both are kept inside
/// `room`. A widget that still does not fit (a small screen) is left out with every widget after it.
pub(super) fn panel(owner: &ModId, spec: &PanelSpec, tab: usize, room: (i32, i32)) -> Built {
    let width = i32::from(spec.width).max(MIN_PANEL_W).min(room.0.max(MIN_PANEL_W));
    let (left, right) = (PAD, width - PAD);
    let head = head_height(spec.tabs.len());
    let tallest = spec.tabs.iter().map(|tab| column_height(&tab.widgets, right - left)).max().unwrap_or(0);
    let height = (head + tallest + PAD).max(i32::from(spec.height)).min(room.1.max(head + PAD));
    let mut w = Writer::open(width, height, false);

    let close_l = right - CLOSE_W;
    let title = fit(&spec.title, close_l - GAP - left, HEADER_CHAR_X2);
    w.label([left, 6, close_l - GAP, TITLE_H - 2], &title, font::HEADER, "lefttop", false);
    let close_t = (TITLE_H - CLOSE_H) / 2;
    let close = UiInput::ClosePanel { panel: spec.id.clone() };
    w.button([close_l, close_t, right, close_t + CLOSE_H], "x", owner, close);
    w.rule(left, right, TITLE_H, INK);

    let tab = tab.min(spec.tabs.len().saturating_sub(1));
    if spec.tabs.len() > 1 {
        let top = TITLE_H + 1 + GAP;
        let cell = cell_width(right - left, spec.tabs.len());
        let mut x = left;
        for (index, entry) in spec.tabs.iter().enumerate() {
            let pick = UiInput::SelectTab { panel: spec.id.clone(), tab: entry.id.clone() };
            w.button([x, top, x + cell, top + TAB_H], &entry.title, owner, pick);
            if index == tab {
                w.flat([x, top + TAB_H, x + cell, top + TAB_H + TAB_BAR_H], INK);
            }
            x += cell + GAP;
        }
    }

    let mut y = head;
    for widget in spec.tabs.get(tab).map_or(&[][..], |tab| &tab.widgets) {
        let tall = widget_height(widget, right - left);
        if y + tall > height - PAD / 2 {
            break;
        }
        w.widget(owner, &spec.id, widget, left, right, y);
        y += tall + VGAP;
    }
    w.close(width, height)
}

/// The toolbar strip: one push button per registered toolbar button, in registration order, each as wide as its
/// label needs. `None` with no button. A button that would pass `max_width` is left out with those after it.
pub(super) fn toolbar(buttons: &[Owned<ToolbarButtonSpec>], max_width: i32) -> Option<Built> {
    let mut placed = Vec::new();
    let mut x = STRIP_PAD;
    for button in buttons {
        let label = if button.spec.label.is_empty() { &button.spec.id } else { &button.spec.label };
        let chars = i32::try_from(caption(label).chars().count()).unwrap_or(i32::MAX / 16);
        let wide = (chars * BODY_CHAR_X2 / 2 + 28).clamp(*STRIP_BUTTON_W.start(), *STRIP_BUTTON_W.end());
        if x + wide + STRIP_PAD > max_width {
            break;
        }
        placed.push((button, label, [x, STRIP_PAD, x + wide, STRIP_PAD + BUTTON_H]));
        x += wide + STRIP_PAD;
    }
    if placed.is_empty() {
        return None;
    }
    let (width, height) = (x, BUTTON_H + 2 * STRIP_PAD);
    let mut w = Writer::open(width, height, false);
    for (button, label, area) in placed {
        w.button(area, label, &button.owner, UiInput::ToolbarButton { id: button.spec.id.clone() });
    }
    Some(w.close(width, height))
}

/// The toast banner: one centred line per toast, oldest at the top, as wide as its longest line needs inside
/// `max_width`. `None` with no toast. No part of it is hit by the mouse.
pub(super) fn toasts(lines: &[&str], max_width: i32) -> Option<Built> {
    if lines.is_empty() {
        return None;
    }
    let longest = lines.iter().map(|line| caption(line).chars().count()).max().unwrap_or(0);
    let wanted = i32::try_from(longest).unwrap_or(i32::MAX / 16) * BODY_CHAR_X2 / 2 + 2 * TOAST_PAD_X;
    let width = wanted.max(TOAST_MIN_W).min(max_width.max(TOAST_MIN_W));
    let count = i32::try_from(lines.len()).unwrap_or(1);
    let height = count * TOAST_LINE_H + 2 * TOAST_PAD_Y;
    let mut w = Writer::open(width, height, true);
    let mut y = TOAST_PAD_Y;
    for line in lines {
        let text = fit(line, width - 2 * TOAST_PAD_X, BODY_CHAR_X2);
        w.label([TOAST_PAD_X, y + 1, width - TOAST_PAD_X, y + TOAST_LINE_H], &text, font::BODY, "centertop", false);
        y += TOAST_LINE_H;
    }
    Some(w.close(width, height))
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::ui::TabSpec;

    use super::*;

    fn owner() -> ModId {
        ModId::new("probe").expect("a valid id")
    }

    fn button(id: &str) -> UiWidget {
        UiWidget::Button { id: id.to_owned(), label: id.to_owned() }
    }

    fn spec() -> PanelSpec {
        let tab = |id: &str, widgets| TabSpec { id: id.to_owned(), title: id.to_owned(), widgets };
        PanelSpec {
            id: "dash".to_owned(),
            title: "Dashboard".to_owned(),
            tabs: vec![
                tab(
                    "one",
                    vec![
                        UiWidget::Label { id: "help".to_owned(), text: "Help".to_owned() },
                        UiWidget::Row(vec![button("a"), button("b"), button("c")]),
                        UiWidget::Separator,
                        UiWidget::Toggle { id: "on".to_owned(), label: "On".to_owned(), value: true },
                        UiWidget::Slider {
                            id: "speed".to_owned(),
                            label: "Speed".to_owned(),
                            min: 0.0,
                            max: 8.0,
                            step: 1.0,
                            value: 3.0,
                        },
                    ],
                ),
                tab("two", vec![button("d")]),
            ],
            width: 320,
            height: 120,
            open: true,
        }
    }

    fn at(built: &Built, x: i32, y: i32) -> Option<UiInput> {
        built.hit_at(x, y).map(|hit| hit.input.clone())
    }

    fn area_of(built: &Built, input: &UiInput) -> [i32; 4] {
        built.hits.iter().find(|hit| hit.input == *input).unwrap_or_else(|| panic!("no {input:?}")).area
    }

    fn centre(area: [i32; 4]) -> (i32, i32) {
        ((area[0] + area[2]) / 2, (area[1] + area[3]) / 2)
    }

    fn widget(panel: &str, widget: &str) -> (String, String) {
        (panel.to_owned(), widget.to_owned())
    }

    /// Behaviour: a point of the panel is the control drawn there (the close button, a tab, a button of a row, a
    /// toggle's box, a slider's `-` or `+`) and means that control's input for its owner; the title, a label, a
    /// rule and the background are no control. Controls never overlap and all lie inside the panel.
    /// Why: port-only; a click must reach exactly the element the player sees under the cursor.
    #[test]
    fn a_point_of_the_panel_is_the_control_drawn_there() {
        let built = panel(&owner(), &spec(), 0, (800, 600));
        assert_eq!(built.width, 320);
        let close = UiInput::ClosePanel { panel: "dash".to_owned() };
        let (x, y) = centre(area_of(&built, &close));
        assert_eq!(at(&built, x, y), Some(close.clone()));
        assert!(x > built.width - PAD - CLOSE_W && y < TITLE_H, "the close button ends the title line");
        // The title and the background under the last widget are no control.
        assert_eq!(at(&built, PAD + 4, 12), None);
        assert_eq!(at(&built, built.width / 2, built.height - 2), None);
        // The tabs, left to right.
        let tab = |id: &str| UiInput::SelectTab { panel: "dash".to_owned(), tab: id.to_owned() };
        let (one, two) = (area_of(&built, &tab("one")), area_of(&built, &tab("two")));
        assert!(one[2] <= two[0] && one[1] == two[1], "{one:?} {two:?}");
        let (x, y) = centre(two);
        assert_eq!(at(&built, x, y), Some(tab("two")));
        // The row's buttons are side by side on one line, in order.
        let press = |id: &str| {
            let (panel, widget) = widget("dash", id);
            UiInput::Button { panel, widget }
        };
        let row: Vec<[i32; 4]> = ["a", "b", "c"].iter().map(|id| area_of(&built, &press(id))).collect();
        assert!(row.windows(2).all(|pair| pair[0][2] < pair[1][0] && pair[0][1] == pair[1][1]), "{row:?}");
        let (x, y) = centre(row[1]);
        assert_eq!(at(&built, x, y), Some(press("b")));
        assert_eq!(at(&built, row[0][2] + 1, y), None, "the gap between two buttons is nobody's");
        // The toggle is its box; its label is not a control.
        let (panel_id, toggle_id) = widget("dash", "on");
        let toggle = UiInput::Toggle { panel: panel_id, widget: toggle_id };
        let box_area = area_of(&built, &toggle);
        let (x, y) = centre(box_area);
        assert_eq!(at(&built, x, y), Some(toggle));
        assert_eq!(at(&built, box_area[2] + GAP + 4, y), None);
        // The slider: `-` left of `+`, one step each way.
        let moved = |steps| {
            let (panel, widget) = widget("dash", "speed");
            UiInput::Slider { panel, widget, steps }
        };
        let (down, up) = (area_of(&built, &moved(-1)), area_of(&built, &moved(1)));
        assert!(down[2] < up[0] && up[2] == built.width - PAD, "{down:?} {up:?}");
        // Every control is inside the panel, belongs to the owner and overlaps no other.
        for (i, hit) in built.hits.iter().enumerate() {
            let [l, t, r, b] = hit.area;
            assert!(0 <= l && l < r && r <= built.width && 0 <= t && t < b && b <= built.height, "{hit:?}");
            assert_eq!(hit.owner, owner());
            for other in &built.hits[i + 1..] {
                let [ol, ot, or, ob] = other.area;
                assert!(r <= ol || or <= l || b <= ot || ob <= t, "{hit:?} overlaps {other:?}");
                assert_ne!(hit.cid, other.cid);
            }
        }
        assert_eq!(built.checks.len(), 1);
        assert!(built.checks[0].1, "the checkbox shows the toggle's value");
    }

    /// Behaviour: only the tab that shows has its widgets drawn; the panel keeps one size for all its tabs.
    /// Why: port-only; a tab is a page of the same window.
    #[test]
    fn only_the_tab_that_shows_is_drawn_and_the_panel_keeps_its_size() {
        let (first, second) = (panel(&owner(), &spec(), 0, (800, 600)), panel(&owner(), &spec(), 1, (800, 600)));
        let names = |built: &Built| -> Vec<String> {
            built
                .hits
                .iter()
                .filter_map(|hit| match &hit.input {
                    UiInput::Button { widget, .. } => Some(widget.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(names(&first), ["a", "b", "c"]);
        assert_eq!(names(&second), ["d"]);
        assert_eq!((first.width, first.height), (second.width, second.height));
        // A tab index past the end shows the last tab.
        assert_eq!(names(&panel(&owner(), &spec(), 9, (800, 600))), ["d"]);
        // One tab: no tab strip.
        let mut single = spec();
        single.tabs.truncate(1);
        let built = panel(&owner(), &single, 0, (800, 600));
        assert!(!built.hits.iter().any(|hit| matches!(hit.input, UiInput::SelectTab { .. })));
    }

    /// Behaviour: a panel is as tall as it asked or as its tallest tab needs, never bigger than the room; what does
    /// not fit a small room is left out, never drawn outside the panel.
    /// Why: port-only; `PanelSpec` sizes are the mod's wish, the screen is the limit.
    #[test]
    fn a_panel_grows_to_its_tallest_tab_and_stays_inside_the_room() {
        let built = panel(&owner(), &spec(), 0, (800, 600));
        assert!(built.height > 120, "the first tab needs more than the 120 asked: {}", built.height);
        let mut tall = spec();
        tall.height = 500;
        assert_eq!(panel(&owner(), &tall, 0, (800, 600)).height, 500);
        let small = panel(&owner(), &spec(), 0, (200, 110));
        assert_eq!((small.width, small.height), (200, 110));
        assert!(small.hits.iter().all(|hit| hit.area[2] <= 200 && hit.area[3] <= 110), "{:?}", small.hits);
        assert!(small.hits.iter().any(|hit| matches!(hit.input, UiInput::ClosePanel { .. })), "it can still be closed");
        assert!(!small.hits.iter().any(|hit| matches!(hit.input, UiInput::Slider { .. })), "the slider had no room");
    }

    /// Behaviour: the toolbar strip has one button per registered toolbar button, in registration order, each
    /// meaning its own id for its own mod; no button, no strip.
    /// Why: port-only; `RegisterToolbarButton` promises a button that fires a `UiAction` with that id.
    #[test]
    fn the_toolbar_has_one_button_per_registration() {
        assert_eq!(toolbar(&[], 800), None);
        let entry = |owner: &str, id: &str, label: &str| Owned {
            owner: ModId::new(owner).expect("a valid id"),
            spec: ToolbarButtonSpec {
                id: id.to_owned(),
                label: label.to_owned(),
                tooltip: String::new(),
                icon_tgi: None,
            },
        };
        let buttons = [entry("one", "cam", "Camera"), entry("two", "roads", "Zone Paint Tool"), entry("two", "x", "")];
        let built = toolbar(&buttons, 800).expect("a strip");
        let meant: Vec<(&str, UiInput)> =
            built.hits.iter().map(|hit| (hit.owner.as_str(), hit.input.clone())).collect();
        let click = |id: &str| UiInput::ToolbarButton { id: id.to_owned() };
        assert_eq!(meant, [("one", click("cam")), ("two", click("roads")), ("two", click("x"))]);
        assert!(built.hits.windows(2).all(|pair| pair[0].area[2] <= pair[1].area[0]));
        assert!(built.hits[1].area[2] - built.hits[1].area[0] > built.hits[0].area[2] - built.hits[0].area[0]);
        assert!(built.hits.iter().all(|hit| hit.area[2] <= built.width && hit.area[3] <= built.height));
        assert!(built.script.contains("caption=\"x\""), "a button with no label shows its id");
        // A strip with room for one button only.
        assert_eq!(toolbar(&buttons, 100).expect("a strip").hits.len(), 1);
    }

    /// Behaviour: the toast banner has one line per toast, is as wide as its longest line inside the screen, and
    /// lets the mouse through everywhere.
    /// Why: port-only; a toast is read, never clicked, and must not take a click from the city under it.
    #[test]
    fn the_toast_banner_holds_its_lines_and_lets_the_mouse_through() {
        assert_eq!(toasts(&[], 800), None);
        let built = toasts(&["Placed 2x2 Road Roundabout", "Network: Avenue"], 800).expect("a banner");
        assert!(built.hits.is_empty());
        assert_eq!(built.height, 2 * TOAST_LINE_H + 2 * TOAST_PAD_Y);
        assert!(built.script.contains("Placed 2x2 Road Roundabout") && built.script.contains("Network: Avenue"));
        let windows = built.script.lines().filter(|line| line.contains("<LEGACY")).count();
        let through = built.script.lines().filter(|line| line.contains("winflag_ignoremouse=yes")).count();
        assert_eq!((windows, through), (3, 3));
        let long = "x".repeat(90);
        assert_eq!(toasts(&[&long], 300).expect("a banner").width, 300);
    }

    /// Behaviour: texts a mod wrote cannot break the script: quotes and line breaks are replaced, long captions are
    /// cut to their control, and a long label wraps over several lines.
    /// Why: the script tokenizer has no escapes; a quote in a caption would end it.
    #[test]
    fn mod_texts_cannot_break_the_script() {
        let mut odd = spec();
        odd.title = "A \"quoted\"\ntitle that is far too long for a panel this narrow".to_owned();
        odd.tabs[0].widgets[0] = UiWidget::Label {
            id: "help".to_owned(),
            text: "Click the first cell, then the last one. Right click drops the first cell.".to_owned(),
        };
        let built = panel(&owner(), &odd, 0, (800, 600));
        for line in built.script.lines().filter(|line| line.contains("caption=")) {
            assert_eq!(line.matches('"').count(), 2, "{line}");
        }
        assert!(built.script.contains("wrapped=yes"), "the long label wraps");
        assert!(built.script.contains("..."), "the long title is cut");
        assert_eq!(slider_text(3.0, 1.0), "3");
        assert_eq!(slider_text(0.25, 0.05), "0.25");
        assert_eq!(slider_text(2.5, 1.0), "2.50");
    }
}
