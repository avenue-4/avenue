//! The Mods screen drawn as a UI script (the original's `<LEGACY ...>` format), so the game's own
//! UI script service builds it from the same controls as every retail window, written as the retail option
//! dialogs write theirs: transparent `WinText` labels in the dialogs' font styles and colour, the Play
//! Options checkbox, the Graphic Options push button, and `WinLineInput`. Each control that does
//! something has an ID that encodes its [`Action`] ([`action_for`] reads it back).

use std::fmt::Write;

use av_mods::Widget;
use framework::cast::*;

use super::model::{Action, SETTINGS_ROWS_MAX, View};

/// The generated panel's width (in the game's 2D pixels).
pub const WIDTH: i32 = 600;
/// The generated panel's side margin; inside the retail frame the content lines up with its Accept button.
const MARGIN: i32 = 16;
const RETAIL_PAD: i32 = 4;
/// The column header line above the list (Play Options' "On" header is 21 high, 0xca57da80 at (224,6)-(346,27)).
const HEADER_H: i32 = 22;
/// One mod: the headline (`GenBodyMedium`) over the detail line (`PUckDate`), its controls centred beside them.
const ROW_H: i32 = 44;
/// One setting: label on the left, its control on the right.
const SETTING_H: i32 = 34;
/// A line of small text (footer and subtitle).
const LINE_H: i32 = 16;
/// The height of the standard push button, matching the Accept button in Graphic Options. The button strip is drawn nine-sliced, so the compact buttons below are the same skin at other sizes.
const BTN_H: i32 = 30;
const BTN_W: i32 = 120;
/// The compact buttons inside rows: a mod's Options, a setting's Apply.
const SMALL_BTN_W: i32 = 76;
const SMALL_BTN_H: i32 = 26;
/// The stepper buttons (`-` / `+`, `<` / `>`) and the value between them.
const STEP_W: i32 = 26;
const STEP_VALUE_W: i32 = 96;
/// Previous / Next in the footer.
const PAGE_BTN_W: i32 = 84;
const PAGE_BTN_H: i32 = 24;
/// Exists only in Avenue: the settings page's scroll bar (shown only when the rows do not all fit):
/// an arrow button at each end, the stepper buttons' skin at this square size, a track between them
/// and a thumb for the visible rows.
const SCROLL_W: i32 = 22;
const SCROLL_THUMB_MIN: i32 = 12;
/// The scroll bar's track (a faint colour of the dialog's palette) and thumb (the rule colour).
const SCROLL_TRACK_COLOR: (u8, u8, u8) = (188, 202, 216);
/// The width of the On and Trust columns (a 16-pixel checkbox centred under its header).
const COL_W: i32 = 44;
const GAP: i32 = 8;
/// The divider rule of Play Options (`GAME_WINDOW_INFO` script 0x0a7df315, control 0xea7e0475 at (7,137)-(366,138)):
/// a 1-pixel `WinFlatRect` filled with the dialog's text colour. Under the header and over the footer.
const RULE_COLOR: (u8, u8, u8) = (63, 73, 103);
/// The fainter rule between two mods or two settings: the fill of Graphic Options' button frame (script
/// 0x8a7e052f, control 0x0a7e153d at (9,397)-(487,427)), a colour of the same dialog's palette.
const ROW_RULE_COLOR: (u8, u8, u8) = (156, 178, 194);
/// The text box frame: a white `WinFlatRect` with all four edges outlined (`style=all`) in the rule colour.
const FIELD_FILL: (u8, u8, u8) = (255, 255, 255);
/// The retail checkbox: Play Options' (`GAME_WINDOW_INFO` script 0x0a7df315, e.g. control 0x4a7f19f6):
/// a 16x16 `WinBtn` with `style=radiocheck` and this image strip.
const CHECKBOX_IMAGE: &str = "{1abe787d,14416245}";
const CHECKBOX: i32 = 16;
/// The retail push button: Graphic Options' Accept, Cancel and Default Settings (`VIDEO_WINDOW_INFO` script
/// 0x8a7e052f, e.g. control 0xea57da59), `style=standard` with this image strip and the `GenButton` font.
const BUTTON_IMAGE: &str = "{46a006b0,144161eb}";
/// The window flags of the retail labels: no private buffer (a transparent one is keyed on magenta, and the
/// antialiased glyphs drew magenta into it), not hit by the mouse.
const TEXT_WIN_FLAGS: &str = "winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=no winflag_ignoremouse=yes";
/// The window flags of the retail checkboxes (Play Options: a private buffer, transparent and erased).
const WIN_FLAGS: &str = "winflag_visible=yes winflag_enabled=yes winflag_pbuff=yes winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=no";
/// The window flags and caption colours of the retail push button. `winflag_alphablend=yes` is Play Options'
/// Credits' (0x0a57da65 in script 0x0a7df315): the image strip's translucent rounded shadow is blended instead
/// of copied, so the corners are not black. (Graphic Options' Accept 0xea57da59 has `no`, but sits in a
/// frame that already composes it.) Caption colours are Accept's.
const BUTTON_STYLE: &str = "winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=yes colorfontnormal=(63,73,103) colorfontdisabled=(102,102,102) colorfonthilited=(63,73,103) colorfontnormalbkg=(0,0,0) colorfontdisabledbkg=(0,0,0) colorfonthilitedbkg=(0,0,0)";

/// Font styles used by dialog text, as defined in the FontStyle.ini "Font Styles" table. Each style is registered as the window manager's system font with its ID via `SetFontStyle`.
pub mod font {
    /// `GenHeader` (`StocletITC` 18 bold): dialog titles.
    pub const HEADER: u32 = 0x4a80_9916;
    /// `GenBodyMedium` (Arta 13): the option labels of Play Options and Graphic Options.
    pub const BODY: u32 = 0x4a80_9917;
    /// `PUckDate` (Arta 11): the retail UI's small text.
    pub const SMALL: u32 = 0x4a80_9912;
    /// `GenButton` (Arta 16): the captions of the retail push buttons.
    pub const BUTTON: u32 = 0x4a80_9919;
}
/// The text colour of every label on the retail option dialogs (`forecolor=(63,73,103)` in both scripts).
const TEXT_COLOR: (u8, u8, u8) = (63, 73, 103);
/// Their `bkgcolor=(0,0,0)` (the background the `aa=bg` dialog fonts antialias against).
const TEXT_BACKGROUND: (u8, u8, u8) = (0, 0, 0);

/// Control IDs: `BASE | kind << 12 | index` (port-only, inside the screen's own window).
pub const BASE: u32 = 0x6d6f_0000;
const KIND_TOGGLE_MOD: u32 = 0x1;
const KIND_TOGGLE_TRUST: u32 = 0x3;
const KIND_OPEN_SETTINGS: u32 = 0x2;
const KIND_NAV: u32 = 0x4;
const KIND_TOGGLE: u32 = 0x5;
const KIND_STEP_DOWN: u32 = 0x6;
const KIND_STEP_UP: u32 = 0x7;
const KIND_CYCLE: u32 = 0x8;
const KIND_SET_TEXT: u32 = 0x9;
/// The line input of a text setting (not an action: [`action_for`] reads it on its Set button).
const KIND_TEXT_FIELD: u32 = 0xa;
/// Texts and the panel (no action).
const KIND_STATIC: u32 = 0xf;

const NAV_PREV: u32 = 0;
const NAV_NEXT: u32 = 1;
const NAV_BACK: u32 = 2;
const NAV_CLOSE: u32 = 3;
const NAV_DEFAULTS: u32 = 4;
const NAV_ACCEPT: u32 = 5;
const NAV_SCROLL_UP: u32 = 6;
const NAV_SCROLL_DOWN: u32 = 7;

/// The IDs of the Accept and Cancel buttons the generated script draws (the retail frame's own
/// Accept and Cancel are mapped onto the same actions by the window procedure).
pub const ACCEPT: u32 = BASE | KIND_NAV << 12 | NAV_ACCEPT;
pub const CANCEL: u32 = BASE | KIND_NAV << 12 | NAV_CLOSE;
/// The settings page's scroll bar arrows (one row up / down).
pub const SCROLL_UP: u32 = BASE | KIND_NAV << 12 | NAV_SCROLL_UP;
pub const SCROLL_DOWN: u32 = BASE | KIND_NAV << 12 | NAV_SCROLL_DOWN;

/// The panel (the first control of the script): its ID.
pub const PANEL: u32 = BASE | KIND_STATIC << 12;

// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_truncation)]
const fn id(kind: u32, index: usize) -> u32 {
    BASE | kind << 12 | (index as u32 & 0xfff)
}

/// The ID of a text setting's line input.
pub fn text_field_id(index: usize) -> u32 {
    id(KIND_TEXT_FIELD, index)
}

/// The action of a control ID; `text_of(id)` reads a line input (for the Set button of a text).
pub fn action_for(cid: u32, text_of: impl Fn(u32) -> Option<String>) -> Option<Action> {
    if cid & 0xffff_0000 != BASE {
        return None;
    }
    let (kind, n) = ((cid >> 12) & 0xf, (cid & 0xfff) as usize);
    Some(match kind {
        KIND_TOGGLE_MOD => Action::ToggleMod(n),
        KIND_TOGGLE_TRUST => Action::ToggleTrust(n),
        KIND_OPEN_SETTINGS => Action::OpenSettings(n),
        KIND_NAV => match n.trunc::<u32>() {
            NAV_PREV => Action::PrevPage,
            NAV_NEXT => Action::NextPage,
            NAV_BACK => Action::Back,
            NAV_CLOSE => Action::Close,
            NAV_DEFAULTS => Action::Defaults,
            NAV_ACCEPT => Action::Accept,
            NAV_SCROLL_UP => Action::Scroll(-1),
            NAV_SCROLL_DOWN => Action::Scroll(1),
            _ => return None,
        },
        KIND_TOGGLE => Action::Toggle(n),
        KIND_STEP_DOWN => Action::Step(n, -1),
        KIND_STEP_UP => Action::Step(n, 1),
        KIND_CYCLE => Action::Cycle(n),
        KIND_SET_TEXT => Action::SetText(n, text_of(text_field_id(n))?),
        _ => return None,
    })
}

/// A string as a script caption: one line, no quotes. The script tokenizer has no escape sequences. Inside a quoted string it reads everything up to the next quote, including `<` and `>`.
pub fn caption(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| match c {
            '"' => '\'',
            '\n' | '\r' | '\t' => ' ',
            c => c,
        })
        .collect();
    // Long lines are cut so that they stay inside the panel (the text control clips anyway).
    if s.chars().count() > 96 { s.chars().take(93).collect::<String>() + "..." } else { s }
}

/// One retail push button as a script line (Graphic Options' Accept: [`BUTTON_IMAGE`], [`BUTTON_STYLE`],
/// `style=standard`). Shared with Play Options' Mods button so it looks like Credits, Accept and Cancel.
pub fn retail_button_script(cid: u32, area: [i32; 4], s: &str) -> String {
    format!(
        "<LEGACY clsid=GZWinBtn iid=IGZWinBtn id={cid:#010x} area=({},{},{},{}) {BUTTON_STYLE} fillcolor=(204,204,204) caption=\"{}\" image={BUTTON_IMAGE} toggle=off triggerondown=off showcaption=yes fill=yes autosize=no wrapcaption=no shiftcaption=yes style=standard gutters=(0,0,0,0) align=center btnclicksnd={{ca47efd9,4a5c31d7}}>",
        area[0],
        area[1],
        area[2],
        area[3],
        caption(s)
    )
}

/// `s` cut with an ellipsis at a word boundary (when there is one) to at most `max` characters, so a
/// one-line label never clips mid-word at its control's right edge.
fn ellipsize(s: &str, max: usize) -> String {
    let s = caption(s);
    if s.chars().count() <= max || max < 4 {
        return s;
    }
    let cut: String = s.chars().take(max - 3).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > max / 2 => cut[..i].to_string(),
        _ => cut,
    };
    format!("{}...", cut.trim_end_matches([' ', ',', ';', ':', '.']))
}

struct Script {
    text: String,
    statics: usize,
}

impl Script {
    /// A label as the retail option dialogs write theirs: transparent (`opaque=no`; the text control's
    /// default is opaque, which fills the area with the fill colour, black when unset), one line, the dialog's
    /// text colour and the given font style. `bkgcolor=(0,0,0)` as in the retail scripts: the dialog fonts are
    /// `aa=bg`.
    fn text_styled(&mut self, area: [i32; 4], s: &str, font: u32, align: &str) {
        self.statics += 1;
        let ((r, g, b), (br, bg, bb)) = (TEXT_COLOR, TEXT_BACKGROUND);
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinText iid=IGZWinText id={:#010x} area=({},{},{},{}) caption=\"{}\" font={font:#010x} align={align} wrapped=no opaque=no forecolor=({r},{g},{b}) bkgcolor=({br},{bg},{bb}) gutters=(2,2) {TEXT_WIN_FLAGS}>",
            id(KIND_STATIC, self.statics),
            area[0],
            area[1],
            area[2],
            area[3],
            caption(s)
        );
    }

    fn text(&mut self, area: [i32; 4], s: &str) {
        self.text_styled(area, s, font::BODY, "lefttop");
    }

    fn small(&mut self, area: [i32; 4], s: &str) {
        self.text_styled(area, s, font::SMALL, "lefttop");
    }

    fn button(&mut self, cid: u32, area: [i32; 4], s: &str) {
        let _ = writeln!(self.text, "  {}", retail_button_script(cid, area, s));
    }

    /// The retail checkbox ([`CHECKBOX_IMAGE`]) at (x, y). The caption names it but is not shown, as on
    /// Play Options, where the label is a text beside it; its state is set after the build
    /// ([`checkbox_states`]).
    fn checkbox(&mut self, cid: u32, x: i32, y: i32, s: &str) {
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinBtn iid=IGZWinBtn id={cid:#010x} area=({x},{y},{},{}) {WIN_FLAGS} fillcolor=(204,204,204) caption=\"{}\" image={CHECKBOX_IMAGE} toggle=off triggerondown=off showcaption=no fill=yes autosize=no wrapcaption=no shiftcaption=no style=radiocheck gutters=(0,0,0,0) align=center btnclicksnd={{ca4d1943,2a5c322b}}>",
            x + CHECKBOX,
            y + CHECKBOX,
            caption(s)
        );
    }

    /// A 1-pixel rule from `l` to `r` at `y`, as Play Options' divider (0xea7e0475: a filled `WinFlatRect`
    /// with that dialog's window flags; not hit by the mouse here, so it never takes a click from a row).
    fn rule(&mut self, l: i32, r: i32, y: i32, (cr, cg, cb): (u8, u8, u8)) {
        self.statics += 1;
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id={:#010x} area=({l},{y},{r},{}) fillcolor=({cr},{cg},{cb}) winflag_visible=yes winflag_enabled=yes winflag_pbuff=yes winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=no winflag_ignoremouse=yes colorleft=(0,0,0) colortop=(0,0,0) colorright=(0,0,0) colorbottom=(0,0,0)>",
            id(KIND_STATIC, self.statics),
            y + 1
        );
    }

    /// A filled rectangle that the mouse passes through (the scroll bar's track and thumb).
    fn flat(&mut self, area: [i32; 4], (cr, cg, cb): (u8, u8, u8)) {
        self.statics += 1;
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id={:#010x} area=({},{},{},{}) fillcolor=({cr},{cg},{cb}) winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_alphablend=no winflag_ignoremouse=yes colorleft=(0,0,0) colortop=(0,0,0) colorright=(0,0,0) colorbottom=(0,0,0)>",
            id(KIND_STATIC, self.statics),
            area[0],
            area[1],
            area[2],
            area[3]
        );
    }

    /// The frame of a text box: [`FIELD_FILL`] with a 1-pixel outline in [`RULE_COLOR`] on every edge
    /// (`style=all`, `WinFlatRect` outline flags 0xF; the edge colours are its `colorleft`..`colorbottom`).
    fn field_frame(&mut self, area: [i32; 4]) {
        self.statics += 1;
        let ((fr, fg, fb), (r, g, b)) = (FIELD_FILL, RULE_COLOR);
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id={:#010x} area=({},{},{},{}) fillcolor=({fr},{fg},{fb}) winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_alphablend=no winflag_ignoremouse=yes style=all colorleft=({r},{g},{b}) colortop=({r},{g},{b}) colorright=({r},{g},{b}) colorbottom=({r},{g},{b})>",
            id(KIND_STATIC, self.statics),
            area[0],
            area[1],
            area[2],
            area[3]
        );
    }

    fn line_input(&mut self, cid: u32, area: [i32; 4], value: &str) {
        let _ = writeln!(
            self.text,
            "  <LEGACY clsid=GZWinLineInput iid=IGZWinLineInput id={cid:#010x} area=({},{},{},{}) caption=\"{}\" fillcolor=(255,255,255) forecolor=(0,0,0) colorfontnormal=(0,0,0) colorfontdisabled=(102,102,102) colorfonthilited=(0,0,0) winflag_visible=yes winflag_enabled=yes>",
            area[0],
            area[1],
            area[2],
            area[3],
            caption(value)
        );
    }
}

/// The checkbox IDs of a view with the state each one shows: set on the built buttons, as
/// `GamePreferencesWinProc` sets Play Options' with `SetButtonToggleState`.
pub fn checkbox_states(view: &View) -> Vec<(u32, bool)> {
    if view.is_settings {
        return view
            .settings
            .iter()
            .enumerate()
            .skip(view.scroll)
            .take(view.visible_rows)
            .filter(|(_, c)| matches!(c.widget, Widget::Checkbox))
            .map(|(i, c)| (id(KIND_TOGGLE, i), c.value == "on"))
            .collect();
    }
    view.rows
        .iter()
        .enumerate()
        .flat_map(|(i, r)| [(id(KIND_TOGGLE_MOD, i), r.enabled), (id(KIND_TOGGLE_TRUST, i), r.trusted)])
        .collect()
}

/// The page-level buttons' row: the bottom of the panel, inside the margin.
fn bottom_row(h: i32, titled: bool) -> i32 {
    if titled { h - MARGIN - BTN_H } else { h - BTN_H }
}

/// The footer lines under the list: the folder line (with Previous / Next beside it), then the restart notice,
/// the boot problems' summary and the last action's answer, one line each.
fn footer_lines(view: &View) -> i32 {
    let extra =
        i32::from(view.restart_notice) + i32::from(view.warning.is_some()) + view.messages.len().min(2).trunc::<i32>();
    1 + extra
}

/// The height of the footer block (its rule included).
fn footer_h(view: &View) -> i32 {
    let first = if view.has_prev || view.has_next { PAGE_BTN_H } else { LINE_H };
    GAP + 1 + 6 + first + (footer_lines(view) - 1) * LINE_H
}

/// The generated panel's title line (the retail frame has its own title).
const TITLE_H: i32 = 34;

/// The top of the body: under the title (generated panel) or at the top of the content area (retail frame).
fn body_top(titled: bool) -> i32 {
    if titled { 8 + TITLE_H } else { 2 }
}

/// The settings page's head: the subtitle line and its rule.
const SETTINGS_HEAD_H: i32 = LINE_H + 6 + 1 + 2;

/// The notice lines under a settings page's rows: the restart notice and the last action's answer.
fn settings_notice_lines(view: &View) -> i32 {
    i32::from(view.restart_notice) + view.messages.len().min(2).trunc::<i32>()
}

/// How many setting rows fit between the page's head (from `top`) and the notices above the bottom button row
/// (at `by`), with a gap on each side of the notices, so no row ever reaches "Reset Defaults" / "Back to Mods".
fn settings_rows_room(view: &View, top: i32, by: i32) -> usize {
    let rows_top = top + SETTINGS_HEAD_H;
    let limit = by - GAP - settings_notice_lines(view) * LINE_H - GAP;
    usize::try_from((limit - rows_top) / SETTING_H).unwrap_or(0).max(1)
}

/// Exists only in Avenue: the setting rows a panel of height `h` shows at once ([`script_sized`]
/// when `titled` is false, [`script`] when true); the screen hands it to
/// `ScreenModel::set_visible_rows`, which clamps the scroll.
pub fn settings_rows_fit(view: &View, h: i32, titled: bool) -> usize {
    settings_rows_room(view, body_top(titled), bottom_row(h, titled))
}

/// The panel's height for a view (the generated panel, with its title and buttons): the list has a row per mod and
/// per thing that did not load. A settings page is capped at [`SETTINGS_ROWS_MAX`] rows (it scrolls past them).
pub fn height(view: &View) -> i32 {
    let body = if view.is_settings {
        SETTINGS_HEAD_H
            + view.settings.len().clamp(1, SETTINGS_ROWS_MAX).trunc::<i32>() * SETTING_H
            + settings_notice_lines(view) * LINE_H
            + GAP
    } else {
        HEADER_H + 1 + (view.rows.len() + view.problems.len()).max(1).trunc::<i32>() * ROW_H + footer_h(view)
    };
    body_top(true) + body + GAP + BTN_H + MARGIN
}

/// The script of one view: a `WinFlatRect` panel with its title and every control as its child.
pub fn script(view: &View) -> String {
    build(view, WIDTH, height(view), true)
}

/// [`script`] for a panel of `width` x `h` inside the retail frame's content area: no title (the frame's title
/// says it) and, on the list, no Accept / Cancel (the frame's own are used). A settings page draws its own
/// "Back to Mods" and "Reset Defaults" on its last 30 pixels: the caller gives it the frame's button row too
/// and hides the frame's Accept and Cancel.
pub fn script_sized(view: &View, width: i32, h: i32) -> String {
    build(view, width, h, false)
}

/// Characters of a font that fit in `px` pixels (`GenBodyMedium`, Arta 13, ~6.5 px per character; `PUckDate`,
/// Arta 11, ~5 px), for the ellipsis of a one-line text.
fn fit(px: i32, per_char_x2: i32) -> usize {
    usize::try_from((px * 2 / per_char_x2).max(8)).unwrap_or(8)
}

fn build(view: &View, width: i32, h: i32, titled: bool) -> String {
    let mut s = Script { text: String::new(), statics: 0 };
    if titled {
        // Standalone fallback: an opaque flat panel.
        let _ = writeln!(
            s.text,
            "<LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id={PANEL:#010x} area=(0,0,{width},{h}) fillcolor=(214,222,232) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>"
        );
    } else {
        // Inside the retail frame: transparent, so the dialog's own inner panel shows through.
        let _ = writeln!(
            s.text,
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id={PANEL:#010x} area=(0,0,{width},{h}) paint=no fill=no titlebar=no closevisible=no minmaxvisible=no gobackvisible=no moveable=no sizeable=no bluebar=no sidebar=no winflag_visible=yes winflag_enabled=yes winflag_pbuff=no winflag_pbufftrans=yes winflag_pbufferase=yes winflag_alphablend=no>\n<CHILDREN>"
        );
    }
    let left = if titled { MARGIN } else { RETAIL_PAD };
    let right = width - left;
    if titled {
        s.text_styled([left, 8, right, 8 + TITLE_H], &view.title, font::HEADER, "lefttop");
    }
    let y = body_top(titled);
    let by = bottom_row(h, titled);
    if view.is_settings {
        settings_page(&mut s, view, left, right, y, by);
        // Page buttons: back to the list on the right (where Accept / Cancel are on the list), defaults on the left.
        s.button(nav(NAV_DEFAULTS), [left, by, left + BTN_W, by + BTN_H], "Reset Defaults");
        s.button(nav(NAV_BACK), [right - BTN_W, by, right, by + BTN_H], "Back to Mods");
    } else {
        let footer_top = if titled { by - GAP - footer_h(view) } else { h - footer_h(view) };
        mod_list(&mut s, view, left, right, y);
        footer(&mut s, view, left, right, footer_top);
        if titled {
            s.button(nav(NAV_ACCEPT), [right - 2 * BTN_W - GAP, by, right - BTN_W - GAP, by + BTN_H], "Accept");
            s.button(nav(NAV_CLOSE), [right - BTN_W, by, right, by + BTN_H], "Cancel");
        }
    }
    s.text.push_str("</CHILDREN>\n");
    s.text
}

fn nav(n: u32) -> u32 {
    BASE | KIND_NAV << 12 | n
}

/// The list: column headers and their rule, then one row per mod (headline and detail on the left; the On and
/// Trust checkboxes and, for a mod with settings, its Options button on the same row at the right), then one row
/// per thing that did not load (headline and reason, no control), a faint rule between two rows.
fn mod_list(s: &mut Script, view: &View, left: i32, right: i32, mut y: i32) {
    // Columns from the right: Options (only when a mod of the page has settings), Trust, On.
    let any_options = view.rows.iter().any(|r| r.has_settings);
    let options_l = if any_options { right - SMALL_BTN_W } else { right + GAP };
    let trust_l = options_l - GAP - COL_W;
    let on_l = trust_l - COL_W;
    let text_right = on_l - GAP;
    // Headers as Play Options writes "On" over its checkbox column (GenBodyMedium, centred).
    s.text_styled([left, y, text_right, y + HEADER_H - 2], "Mod", font::BODY, "lefttop");
    s.text_styled([on_l, y, on_l + COL_W, y + HEADER_H - 2], "On", font::BODY, "centertop");
    s.text_styled([trust_l, y, trust_l + COL_W, y + HEADER_H - 2], "Trust", font::BODY, "centertop");
    y += HEADER_H;
    s.rule(left, right, y, RULE_COLOR);
    y += 1;
    if view.rows.is_empty() && view.problems.is_empty() {
        s.small([left, y + 14, right, y + 14 + LINE_H], "No mods installed.");
        return;
    }
    let check_x = |l: i32| l + (COL_W - CHECKBOX) / 2;
    let check_y = (ROW_H - CHECKBOX) / 2;
    for (i, r) in view.rows.iter().enumerate() {
        if i > 0 {
            s.rule(left, right, y - 1, ROW_RULE_COLOR);
        }
        s.text([left, y + 5, text_right, y + 23], &ellipsize(&r.headline(), fit(text_right - left, 13)));
        s.small([left, y + 24, text_right, y + 24 + LINE_H], &ellipsize(r.detail(), fit(text_right - left, 10)));
        s.checkbox(id(KIND_TOGGLE_MOD, i), check_x(on_l), y + check_y, "On");
        s.checkbox(id(KIND_TOGGLE_TRUST, i), check_x(trust_l), y + check_y, "Trust");
        if r.has_settings {
            let t = y + (ROW_H - SMALL_BTN_H) / 2;
            s.button(id(KIND_OPEN_SETTINGS, i), [options_l, t, right, t + SMALL_BTN_H], "Options");
        }
        y += ROW_H;
    }
    // Exists only in Avenue: what did not load, after the mods, one row each with its reason and no control.
    for (i, p) in view.problems.iter().enumerate() {
        if i > 0 || !view.rows.is_empty() {
            s.rule(left, right, y - 1, ROW_RULE_COLOR);
        }
        s.text([left, y + 5, right, y + 23], &ellipsize(&p.headline(), fit(right - left, 13)));
        s.small([left, y + 24, right, y + 24 + LINE_H], &ellipsize(&p.reason, fit(right - left, 10)));
        y += ROW_H;
    }
}

/// The list's footer, from `top`: a rule, the folder line (Previous / Next at its right when there is more than
/// one page), then the restart notice, the boot problems' summary and the last action's answer.
fn footer(s: &mut Script, view: &View, left: i32, right: i32, top: i32) {
    let mut y = top + GAP;
    s.rule(left, right, y, RULE_COLOR);
    y += 1 + 6;
    let paged = view.has_prev || view.has_next;
    let first_h = if paged { PAGE_BTN_H } else { LINE_H };
    let folder_right = if paged { right - 2 * PAGE_BTN_W - GAP - GAP } else { right };
    let ty = y + (first_h - LINE_H) / 2;
    s.small([left, ty, folder_right, ty + LINE_H], &ellipsize(&view.subtitle, fit(folder_right - left, 10)));
    if view.has_prev {
        s.button(
            nav(NAV_PREV),
            [right - 2 * PAGE_BTN_W - GAP, y, right - PAGE_BTN_W - GAP, y + PAGE_BTN_H],
            "Previous",
        );
    }
    if view.has_next {
        s.button(nav(NAV_NEXT), [right - PAGE_BTN_W, y, right, y + PAGE_BTN_H], "Next");
    }
    y += first_h;
    let mut line = |s: &mut Script, text: &str| {
        s.small([left, y, right, y + LINE_H], &ellipsize(text, fit(right - left, 10)));
        y += LINE_H;
    };
    if view.restart_notice {
        line(s, "Restart the game to apply the mod changes.");
    }
    if let Some(w) = &view.warning {
        line(s, w);
    }
    for m in view.messages.iter().take(2) {
        line(s, m);
    }
}

/// A settings page: the subtitle and its rule, then one form row per visible setting (label on the
/// left, its control against the right margin, a faint rule between rows), then the notices, all
/// above the bottom button row at `by`. Exists only in Avenue: when the rows do not all fit, only
/// `view.scroll ..` + the rows that fit are drawn, a scroll bar takes the right edge and the
/// head line says which rows are shown.
fn settings_page(s: &mut Script, view: &View, left: i32, right: i32, mut y: i32, by: i32) {
    let total = view.settings.len();
    let visible = settings_rows_room(view, y, by).min(view.visible_rows.max(1));
    let scrolls = total > visible;
    let first = view.scroll.min(total.saturating_sub(visible));
    let shown = total.min(visible);
    if scrolls {
        let counter = format!("{}-{} of {total}", first + 1, first + shown);
        s.small([left, y, right - 110, y + LINE_H], &ellipsize(&view.subtitle, fit(right - 110 - left, 10)));
        s.text_styled([right - 110, y, right, y + LINE_H], &counter, font::SMALL, "righttop");
    } else {
        s.small([left, y, right, y + LINE_H], &view.subtitle);
    }
    y += LINE_H + 6;
    s.rule(left, right, y, RULE_COLOR);
    y += 1 + 2;
    let rows_top = y;
    // The rows leave the scroll bar's column free.
    let rows_right = if scrolls { right - SCROLL_W - GAP } else { right };
    if view.settings.is_empty() {
        s.small([left, y + 10, right, y + 10 + LINE_H], "This mod has no settings.");
        y += SETTING_H;
    }
    // The stepper group: [-] value [+] (numbers) or [<] value [>] (choices), flush right.
    let right = rows_right;
    let step_l = right - 2 * STEP_W - STEP_VALUE_W - 2 * 4;
    for (i, c) in view.settings.iter().enumerate().skip(first).take(shown) {
        if i > first {
            s.rule(left, right, y - 1, ROW_RULE_COLOR);
        }
        let mid = |hgt: i32| y + (SETTING_H - hgt) / 2;
        let control_l = match &c.widget {
            Widget::Checkbox => right - CHECKBOX,
            Widget::TextField => (left + right) / 2,
            _ => step_l,
        };
        let label_right = control_l - GAP;
        s.text([left, mid(18), label_right, mid(18) + 18], &ellipsize(&c.label, fit(label_right - left, 13)));
        match &c.widget {
            Widget::Checkbox => s.checkbox(id(KIND_TOGGLE, i), right - CHECKBOX, mid(CHECKBOX), &c.label),
            Widget::TextField => {
                let apply_l = right - SMALL_BTN_W + 16;
                let field = [control_l, mid(22), apply_l - GAP, mid(22) + 22];
                s.field_frame(field);
                s.line_input(text_field_id(i), [field[0] + 3, field[1] + 2, field[2] - 3, field[3] - 2], &c.value);
                let t = mid(SMALL_BTN_H);
                s.button(id(KIND_SET_TEXT, i), [apply_l, t, right, t + SMALL_BTN_H], "Apply");
            }
            w => {
                let (down, up) = if matches!(w, Widget::Dropdown { .. }) { ("<", ">") } else { ("-", "+") };
                let t = mid(SMALL_BTN_H);
                s.button(id(KIND_STEP_DOWN, i), [step_l, t, step_l + STEP_W, t + SMALL_BTN_H], down);
                let vl = step_l + STEP_W + 4;
                s.text_styled(
                    [vl, mid(18), vl + STEP_VALUE_W, mid(18) + 18],
                    &ellipsize(&c.value, fit(STEP_VALUE_W, 13)),
                    font::BODY,
                    "centertop",
                );
                s.button(id(KIND_STEP_UP, i), [right - STEP_W, t, right, t + SMALL_BTN_H], up);
            }
        }
        y += SETTING_H;
    }
    let right = if scrolls { rows_right + GAP + SCROLL_W } else { rows_right };
    if scrolls {
        scroll_bar(s, [right - SCROLL_W, rows_top, right, y], first, shown, total);
    }
    y += GAP;
    s.rule(left, right, y - GAP / 2, RULE_COLOR);
    if view.restart_notice {
        s.small([left, y, right, y + LINE_H], "Restart the game to apply the mod changes.");
        y += LINE_H;
    }
    for m in view.messages.iter().take(2) {
        s.small([left, y, right, y + LINE_H], &ellipsize(m, fit(right - left, 10)));
        y += LINE_H;
    }
}

/// The settings page's scroll bar in `area`: the up arrow at the top, the down arrow at the bottom (each one
/// row, [`SCROLL_UP`] / [`SCROLL_DOWN`]), and between them the track with a thumb whose size and place are the
/// shown rows `first .. first + shown` of `total`. Track and thumb are not hit by the mouse.
fn scroll_bar(s: &mut Script, area: [i32; 4], first: usize, shown: usize, total: usize) {
    let [bar_l, bar_t, bar_r, bar_b] = area;
    s.button(SCROLL_UP, [bar_l, bar_t, bar_r, bar_t + SCROLL_W], "^");
    s.button(SCROLL_DOWN, [bar_l, bar_b - SCROLL_W, bar_r, bar_b], "v");
    let (track_t, track_b) = (bar_t + SCROLL_W + 2, bar_b - SCROLL_W - 2);
    let track_h = track_b - track_t;
    if track_h < SCROLL_THUMB_MIN {
        return;
    }
    s.flat([bar_l + 4, track_t, bar_r - 4, track_b], SCROLL_TRACK_COLOR);
    let total_i = total.max(1).trunc::<i32>();
    let thumb_h = (track_h * shown.trunc::<i32>() / total_i).clamp(SCROLL_THUMB_MIN, track_h);
    let max_first = total.saturating_sub(shown).max(1).trunc::<i32>();
    let thumb_t = track_t + (track_h - thumb_h) * first.trunc::<i32>().min(max_first) / max_first;
    s.flat([bar_l + 4, thumb_t, bar_r - 4, thumb_t + thumb_h], RULE_COLOR);
}
