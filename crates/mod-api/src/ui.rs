//! The declarative in-game UI a mod with the `ui` capability registers (docs/MODDING-UI-STANDARD.md, "In-game
//! runtime UI"): panels with tabs, HUD elements, toolbar buttons, key bindings and toasts.
//!
//! This exists only in Avenue: the original game has no mod API, so no function of it matches this
//! layer. A mod only describes what it wants; the game renders it on top of its own UI and sends a
//! `UiAction` back to the mod that owns the element.
//! Every bound below is a host safety bound, not a constant of the original.

use std::ops::RangeInclusive;

use crate::types::Tgi;

/// The slots a manifest's `[ui]` fragment may go into. Every theme places the first seven; the default theme also
/// places `key-bar` (the right end of the key bar), `mayor-view` (where the mayor panel shows its view),
/// `status-strip` (the readouts of the bottom strip) and `region-top` (the top strip over the region).
pub const HUD_SLOTS: [&str; 11] = [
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

/// The most panels one mod may have registered at once.
pub const MAX_PANELS: usize = 8;
/// The most HUD elements one mod may have registered at once.
pub const MAX_HUDS: usize = 4;
/// The most toolbar buttons one mod may have registered at once.
pub const MAX_TOOLBAR_BUTTONS: usize = 8;
/// The most key bindings one mod may have registered at once.
pub const MAX_KEYBINDINGS: usize = 32;
/// The most cheat codes one mod may have registered at once.
pub const MAX_CHEATS: usize = 16;
/// The most tabs of one panel.
pub const MAX_TABS: usize = 8;
/// The most widgets of one panel (all tabs) or HUD element, rows and their children included.
pub const MAX_WIDGETS: usize = 128;
/// How deep `Row`s may nest (a row inside a row inside a row ...).
pub const MAX_DEPTH: usize = 4;
/// The longest id, in bytes.
pub const MAX_ID_BYTES: usize = 64;
/// The longest text (a label, a title, a tooltip, a toast), in bytes.
pub const MAX_TEXT_BYTES: usize = 256;
/// The biggest panel, in points.
pub const MAX_PANEL_SIZE: u16 = 2048;
/// How long a toast stays, in seconds.
pub const TOAST_SECONDS: RangeInclusive<f32> = 0.5..=10.0;
/// The toasts the host keeps waiting for the game to show; an older one is dropped past this.
pub const MAX_PENDING_TOASTS: usize = 16;

/// One control of a panel or HUD element.
#[derive(Clone, PartialEq, Debug)]
pub enum UiWidget {
    Label {
        id: String,
        text: String,
    },
    Button {
        id: String,
        label: String,
    },
    Toggle {
        id: String,
        label: String,
        value: bool,
    },
    Slider {
        id: String,
        label: String,
        min: f32,
        max: f32,
        step: f32,
        value: f32,
    },
    Separator,
    /// Its widgets side by side.
    Row(Vec<UiWidget>),
    /// A line the player types; a commit is a `UiAction` with `Text`.
    TextInput {
        id: String,
        label: String,
        value: String,
        max_len: u16,
    },
    /// One of several options; a pick is a `UiAction` with `Int`, the option's index.
    Choice {
        id: String,
        label: String,
        options: Vec<String>,
        selected: u16,
    },
    /// A bar filled to `value` of `0..=1`.
    Progress {
        id: String,
        label: String,
        value: f32,
    },
    /// A scrolling table; a click on a row is a `UiAction` with `Int`, the row's index.
    Table {
        id: String,
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// A picture from the game's resources.
    Icon {
        id: String,
        icon: Tgi,
        tooltip: String,
    },
    /// A colour sample, for legends.
    Swatch {
        id: String,
        label: String,
        rgba: [u8; 4],
    },
}

impl UiWidget {
    /// Whether the host takes the widget (and the widgets inside it).
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        check_widgets(std::slice::from_ref(self), 0, &mut 0)
    }

    /// The widget's id; `None` for a separator or a row.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        match self {
            UiWidget::Label { id, .. }
            | UiWidget::Button { id, .. }
            | UiWidget::Toggle { id, .. }
            | UiWidget::Slider { id, .. }
            | UiWidget::TextInput { id, .. }
            | UiWidget::Choice { id, .. }
            | UiWidget::Progress { id, .. }
            | UiWidget::Table { id, .. }
            | UiWidget::Icon { id, .. }
            | UiWidget::Swatch { id, .. } => Some(id),
            UiWidget::Separator | UiWidget::Row(_) => None,
        }
    }

    /// The widget with this id, here or inside a row.
    pub fn find_mut(&mut self, wanted: &str) -> Option<&mut UiWidget> {
        if let UiWidget::Row(children) = self {
            return find_in(children, wanted);
        }
        if self.id() == Some(wanted) { Some(self) } else { None }
    }
}

/// The widget with this id in a list, rows searched too.
pub fn find_in<'a>(widgets: &'a mut [UiWidget], wanted: &str) -> Option<&'a mut UiWidget> {
    widgets.iter_mut().find_map(|widget| widget.find_mut(wanted))
}

/// The most options of a [`UiWidget::Choice`].
pub const MAX_CHOICES: usize = 32;
/// The most columns of a [`UiWidget::Table`].
pub const MAX_COLUMNS: usize = 8;
/// The most cells of a [`UiWidget::Table`].
pub const MAX_TABLE_CELLS: usize = 2048;

/// One tab of a panel.
#[derive(Clone, PartialEq, Debug)]
pub struct TabSpec {
    pub id: String,
    pub title: String,
    pub widgets: Vec<UiWidget>,
}

/// A window the mod opens on top of the city view.
#[derive(Clone, PartialEq, Debug)]
pub struct PanelSpec {
    pub id: String,
    pub title: String,
    pub tabs: Vec<TabSpec>,
    /// Size in points (`1..=MAX_PANEL_SIZE`).
    pub width: u16,
    pub height: u16,
    /// Shown now; `crate::UiCommand::SetPanelOpen` changes it later.
    pub open: bool,
}

/// Where a HUD element sits on the city view.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum HudAnchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// An always-on overlay element.
#[derive(Clone, PartialEq, Debug)]
pub struct HudSpec {
    pub id: String,
    pub anchor: HudAnchor,
    pub widgets: Vec<UiWidget>,
}

/// A button in the city toolbar; a click is a `UiAction` with this id.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolbarButtonSpec {
    pub id: String,
    /// The key's name. HUD keys show icons, not names: the name heads the key's tooltip.
    pub label: String,
    /// What the key does: the tooltip's line under the name.
    pub tooltip: String,
    /// An icon in the game's resources (type, group, instance); `None` shows the HUD's own icon for mod keys.
    pub icon_tgi: Option<(u32, u32, u32)>,
}

/// A key that fires a `UiAction` with this id. `key` and `modifiers` are those of [`crate::KeyEvent`].
#[derive(Clone, PartialEq, Debug)]
pub struct KeybindingSpec {
    pub id: String,
    pub key: u32,
    pub modifiers: u32,
    pub label: String,
}

/// The stable number of a UI element id (FNV-1a over its bytes), what `UiActionEvent::action` carries.
#[must_use]
pub fn action_id(id: &str) -> u32 {
    id.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// The seconds a `ShowToast` stays as the host applies it: `None` when not a number, otherwise pulled into
/// [`TOAST_SECONDS`].
#[must_use]
pub fn clamp_toast_seconds(seconds: f32) -> Option<f32> {
    seconds.is_finite().then(|| seconds.clamp(*TOAST_SECONDS.start(), *TOAST_SECONDS.end()))
}

/// `text` cut to at most `MAX_TEXT_BYTES`, on a character boundary.
#[must_use]
pub fn fit_text(text: &str) -> &str {
    if text.len() <= MAX_TEXT_BYTES {
        return text;
    }
    let mut end = MAX_TEXT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(crate) fn check_id(what: &str, id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err(format!("{what} id \"{}\" must be 1..={MAX_ID_BYTES} bytes", fit_text(id)));
    }
    if !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')) {
        return Err(format!("{what} id \"{id}\" may only hold ASCII letters, digits, '_', '-' and '.'"));
    }
    Ok(())
}

pub(crate) fn check_text(what: &str, text: &str) -> Result<(), String> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!("{what} is over {MAX_TEXT_BYTES} bytes"));
    }
    Ok(())
}

/// Checks a list of widgets; `count` adds up every widget seen so far.
fn check_widgets(widgets: &[UiWidget], depth: usize, count: &mut usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("rows nest deeper than {MAX_DEPTH}"));
    }
    for widget in widgets {
        *count += 1;
        if *count > MAX_WIDGETS {
            return Err(format!("over {MAX_WIDGETS} widgets"));
        }
        match widget {
            UiWidget::Label { id, text } => {
                check_id("a label", id)?;
                check_text("a label's text", text)?;
            }
            UiWidget::Button { id, label } | UiWidget::Toggle { id, label, .. } => {
                check_id("a control", id)?;
                check_text("a control's label", label)?;
            }
            UiWidget::Slider { id, label, min, max, step, value } => {
                check_id("a slider", id)?;
                check_text("a slider's label", label)?;
                if ![min, max, step, value].iter().all(|v| v.is_finite()) || min > max || *step < 0.0 {
                    return Err(format!("the slider {id} needs finite values, min <= max and step >= 0"));
                }
            }
            UiWidget::Separator => {}
            UiWidget::Row(children) => check_widgets(children, depth + 1, count)?,
            UiWidget::TextInput { id, label, value, max_len } => {
                check_id("a text input", id)?;
                check_text("a text input's label", label)?;
                check_text("a text input's value", value)?;
                if usize::from(*max_len) > MAX_TEXT_BYTES || value.len() > usize::from(*max_len) {
                    return Err(format!("the text input {id} is longer than its limit allows"));
                }
            }
            UiWidget::Choice { id, label, options, selected } => {
                check_id("a choice", id)?;
                check_text("a choice's label", label)?;
                if options.is_empty() || options.len() > MAX_CHOICES || usize::from(*selected) >= options.len() {
                    return Err(format!("the choice {id} needs 1..={MAX_CHOICES} options and one of them selected"));
                }
                options.iter().try_for_each(|option| check_text("an option", option))?;
            }
            UiWidget::Progress { id, label, value } => {
                check_id("a progress bar", id)?;
                check_text("a progress bar's label", label)?;
                if !(0.0..=1.0).contains(value) {
                    return Err(format!("the progress of {id} is not in 0..=1"));
                }
            }
            UiWidget::Table { id, columns, rows } => {
                check_id("a table", id)?;
                if columns.is_empty() || columns.len() > MAX_COLUMNS {
                    return Err(format!("the table {id} needs 1..={MAX_COLUMNS} columns"));
                }
                if rows.len().saturating_mul(columns.len()) > MAX_TABLE_CELLS
                    || rows.iter().any(|row| row.len() != columns.len())
                {
                    return Err(format!("the table {id} has uneven rows or over {MAX_TABLE_CELLS} cells"));
                }
                columns.iter().chain(rows.iter().flatten()).try_for_each(|cell| check_text("a table cell", cell))?;
            }
            UiWidget::Icon { id, tooltip, .. } => {
                check_id("an icon", id)?;
                check_text("an icon's tooltip", tooltip)?;
            }
            UiWidget::Swatch { id, label, .. } => {
                check_id("a swatch", id)?;
                check_text("a swatch's label", label)?;
            }
        }
    }
    Ok(())
}

impl PanelSpec {
    /// Whether the host takes the panel: ids, texts, sizes and counts within the bounds above, sliders sane.
    ///
    /// # Errors
    /// Why the panel is refused.
    pub fn check(&self) -> Result<(), String> {
        check_id("a panel", &self.id)?;
        check_text("the panel title", &self.title)?;
        if self.tabs.is_empty() || self.tabs.len() > MAX_TABS {
            return Err(format!("the panel {} needs 1..={MAX_TABS} tabs", self.id));
        }
        if !(1..=MAX_PANEL_SIZE).contains(&self.width) || !(1..=MAX_PANEL_SIZE).contains(&self.height) {
            return Err(format!("the panel {} must be 1..={MAX_PANEL_SIZE} points on each side", self.id));
        }
        let mut count = 0;
        for tab in &self.tabs {
            check_id("a tab", &tab.id)?;
            check_text("a tab title", &tab.title)?;
            check_widgets(&tab.widgets, 0, &mut count)?;
        }
        Ok(())
    }

    /// The widget with this id in any tab.
    pub fn widget_mut(&mut self, id: &str) -> Option<&mut UiWidget> {
        self.tabs.iter_mut().find_map(|tab| find_in(&mut tab.widgets, id))
    }
}

impl HudSpec {
    /// Whether the host takes the HUD element.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        check_id("a HUD element", &self.id)?;
        check_widgets(&self.widgets, 0, &mut 0)
    }

    /// The widget with this id.
    pub fn widget_mut(&mut self, id: &str) -> Option<&mut UiWidget> {
        find_in(&mut self.widgets, id)
    }
}

impl ToolbarButtonSpec {
    /// Whether the host takes the button.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        check_id("a toolbar button", &self.id)?;
        check_text("a toolbar button's label", &self.label)?;
        check_text("a toolbar button's tooltip", &self.tooltip)
    }
}

impl KeybindingSpec {
    /// Whether the host takes the key binding.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        check_id("a key binding", &self.id)?;
        check_text("a key binding's label", &self.label)
    }
}

/// Whether the host takes a cheat code: 1..=`MAX_ID_BYTES` bytes of printable ASCII with no space.
///
/// # Errors
/// Why it is refused.
pub fn check_cheat(code: &str, help: &str) -> Result<(), String> {
    if code.is_empty() || code.len() > MAX_ID_BYTES || !code.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!("the cheat code \"{}\" must be 1..={MAX_ID_BYTES} printable ASCII bytes", fit_text(code)));
    }
    check_text("a cheat's help", help)
}

#[cfg(test)]
mod tests {
    /// Behaviour: the fragment slots a mod may name are exactly the theme's slots, in the same order.
    /// Why: a manifest's `[ui]` fragment is checked against this list when it is parsed, before any theme loads;
    /// the game's theme places fragments by the same names, so the two lists cannot drift. The list is pinned here so
    /// the published package (which ships without the theme) still checks it; inside the engine checkout the test
    /// also reads the theme's source and compares the two.
    #[test]
    fn hud_slots_equal_theme_slots() {
        let pinned = [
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
        assert_eq!(pinned, super::HUD_SLOTS);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../avenue-ui/src/theme.rs");
        let Ok(theme) = std::fs::read_to_string(path) else { return };
        let start = theme.find("pub const SLOTS: [&str; ").expect("the theme lists its slots");
        let list = &theme[start..];
        let list = &list[list.find('[').expect("type")..];
        let list = &list[list.find("= [").expect("value") + 3..list.find("];").expect("end")];
        let theme_slots: Vec<&str> =
            list.split(',').map(|slot| slot.trim().trim_matches('"')).filter(|slot| !slot.is_empty()).collect();
        assert_eq!(theme_slots, super::HUD_SLOTS);
    }

    use super::*;

    fn slider(value: f32) -> UiWidget {
        UiWidget::Slider { id: "speed".into(), label: "Speed".into(), min: 0.0, max: 2.0, step: 0.1, value }
    }

    fn panel(widgets: Vec<UiWidget>) -> PanelSpec {
        PanelSpec {
            id: "dash".into(),
            title: "Dashboard".into(),
            tabs: vec![TabSpec { id: "main".into(), title: "Main".into(), widgets }],
            width: 320,
            height: 200,
            open: true,
        }
    }

    #[test]
    fn a_sane_panel_is_taken_and_widgets_are_found_inside_rows() {
        let mut p = panel(vec![
            UiWidget::Label { id: "funds".into(), text: "§0".into() },
            UiWidget::Separator,
            UiWidget::Row(vec![UiWidget::Toggle { id: "on".into(), label: "On".into(), value: false }, slider(1.0)]),
        ]);
        assert_eq!(p.check(), Ok(()));
        assert!(matches!(p.widget_mut("speed"), Some(UiWidget::Slider { .. })));
        assert!(matches!(p.widget_mut("on"), Some(UiWidget::Toggle { .. })));
        assert!(p.widget_mut("missing").is_none());
    }

    #[test]
    fn bad_panels_are_refused() {
        assert!(panel(vec![slider(f32::NAN)]).check().is_err());
        assert!(
            panel(vec![UiWidget::Slider {
                id: "s".into(),
                label: String::new(),
                min: 2.0,
                max: 1.0,
                step: 0.0,
                value: 1.0
            }])
            .check()
            .is_err()
        );
        assert!(PanelSpec { tabs: Vec::new(), ..panel(Vec::new()) }.check().is_err());
        assert!(PanelSpec { width: 0, ..panel(Vec::new()) }.check().is_err());
        assert!(PanelSpec { id: "has space".into(), ..panel(Vec::new()) }.check().is_err());
        assert!(PanelSpec { title: "x".repeat(MAX_TEXT_BYTES + 1), ..panel(Vec::new()) }.check().is_err());
        let many = vec![UiWidget::Separator; MAX_WIDGETS + 1];
        assert!(panel(many).check().is_err());
        let mut deep = UiWidget::Separator;
        for _ in 0..=MAX_DEPTH + 1 {
            deep = UiWidget::Row(vec![deep]);
        }
        assert!(panel(vec![deep]).check().is_err());
    }

    #[test]
    fn toasts_texts_and_cheats_are_bounded() {
        assert_eq!(clamp_toast_seconds(0.0), Some(0.5));
        assert_eq!(clamp_toast_seconds(3.0), Some(3.0));
        assert_eq!(clamp_toast_seconds(99.0), Some(10.0));
        assert_eq!(clamp_toast_seconds(f32::NAN), None);
        let long = "é".repeat(MAX_TEXT_BYTES);
        let cut = fit_text(&long);
        assert!(cut.len() <= MAX_TEXT_BYTES && cut.chars().all(|c| c == 'é'));
        assert_eq!(fit_text("short"), "short");
        assert!(check_cheat("moolah", "money").is_ok());
        assert!(check_cheat("two words", "").is_err());
        assert!(check_cheat("", "").is_err());
    }

    #[test]
    fn action_ids_are_stable() {
        // FNV-1a 32 of the empty string and of "a", the published test vectors.
        assert_eq!(action_id(""), 0x811c_9dc5);
        assert_eq!(action_id("a"), 0xe40c_292c);
        assert_ne!(action_id("dash/on"), action_id("dash/speed"));
    }
}
