//! The command groups that act on the game around the city: sounds, tools, resources the UI and the log.

use crate::query::PropertyEdit;
use crate::registrar::SettingValue;
use crate::types::{LotConfigId, Tgi};
use crate::ui::{
    HudSpec, KeybindingSpec, MAX_ID_BYTES, MAX_TEXT_BYTES, MAX_WIDGETS, PanelSpec, ToolbarButtonSpec, UiWidget,
};
use crate::ui::{check_id, check_text};
use crate::wire::{wire_enum, wire_tag};
use crate::world::{NetworkKind, ZoneKind};

/// The most sound ids one [`AudioCommand::SuppressSounds`] names.
pub const MAX_SOUND_IDS: usize = 256;
/// The most building styles one command names.
pub const MAX_STYLES: usize = 256;
/// The most property edits one [`ResourceCommand::PatchExemplar`] or one `ExemplarLoaded` answer carries.
pub const MAX_PROPERTY_EDITS: usize = 256;

/// Where suppressed sounds are silenced.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SoundScope {
    Everywhere,
    NetworkConstruction,
    Demolition,
    Zoning,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AudioCommand {
    /// Replaces the sounds the mod silences in `scope`; an empty list gives them back. The game consults the list
    /// when it starts a sound, so no mod code runs on the audio path.
    SuppressSounds { ids: Vec<u32>, scope: SoundScope },
}

/// One of the game's tools.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ToolRef {
    PlopLot { lot: LotConfigId },
    Network { kind: NetworkKind, puzzle_piece: Option<u32> },
    Flora { flora: Tgi },
    Prop { prop: Tgi },
    Zone { zone: ZoneKind },
    Query,
    Bulldoze,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ToolCommand {
    /// Picks the tool up, as choosing it in the game's menus does.
    Arm(ToolRef),
    Disarm,
}

#[derive(Clone, PartialEq, Debug)]
pub enum ResourceCommand {
    /// Changes properties of an exemplar. Only taken inside the `PluginsLoaded` hook.
    PatchExemplar {
        target: Tgi,
        edits: Vec<PropertyEdit>,
    },
    RegisterBuildingStyle {
        id: u32,
        name: String,
    },
    /// Adds the ordinance an exemplar of the mod describes; it is saved in the game's own ordinance records.
    RegisterOrdinance {
        exemplar: Tgi,
    },
    /// A token query dialog texts may use.
    RegisterQueryToken {
        token: String,
    },
    /// A global of the game's scripts.
    SetScriptGlobal {
        name: String,
        value: SettingValue,
    },
}

/// The UI of a mod: what it registers and what it changes later.
#[derive(Clone, PartialEq, Debug)]
pub enum UiCommand {
    /// Adds or replaces (same id) a panel; at most [`crate::ui::MAX_PANELS`] per mod.
    RegisterPanel(PanelSpec),
    /// Adds or replaces (same id) a HUD element; at most [`crate::ui::MAX_HUDS`] per mod.
    RegisterHud(HudSpec),
    /// Adds or replaces (same id) a toolbar button; at most [`crate::ui::MAX_TOOLBAR_BUTTONS`].
    RegisterToolbarButton(ToolbarButtonSpec),
    /// Adds or replaces (same id) a key binding; at most [`crate::ui::MAX_KEYBINDINGS`].
    RegisterKeybinding(KeybindingSpec),
    /// Opens or closes one of the mod's panels.
    SetPanelOpen { id: String, open: bool },
    /// Sets the value of a widget of one of the mod's panels or HUD elements: `Text` for a label or a button's
    /// label, `Bool` for a toggle, `Float` / `Int` for a slider (pulled into its range).
    SetValue { panel_id: String, widget_id: String, value: SettingValue },
    /// A short message near the cursor, for `seconds` (pulled into [`crate::ui::TOAST_SECONDS`]).
    ShowToast { text: String, seconds: f32 },
    /// Changes one of the mod's own settings, checked against its schema; the host marks it to be written to the
    /// mod's settings file.
    SetSetting { key: String, value: SettingValue },
    /// Replaces the widgets shown after the registered ones of one tab of the mod's panel.
    SetWidgets { panel_id: String, tab_id: String, widgets: Vec<UiWidget> },
    /// Replaces the widget with the same id in one of the mod's panels.
    UpdateWidget { panel_id: String, widget: Box<UiWidget> },
    /// Removes the widgets [`UiCommand::SetWidgets`] added to a tab.
    ClearWidgets { panel_id: String, tab_id: String },
    /// API 1.1: adds a key configuration file (by its resource key) to those the city view loads.
    RegisterKeyConfig { tgi: Tgi },
    /// API 1.1: adds or replaces (same id) a button of the mod on the region screen; pressing it sends
    /// `RegionButtonPressed`.
    RegisterRegionButton { id: String, label: String, enabled: bool },
    /// API 1.1: asks the player a yes-or-no question; the answer comes as `ConfirmAnswered` with the same id.
    ShowConfirm { id: String, text: String },
    /// API 1.1: shows the progress of the mod's region task `id`: `done` of `total` steps.
    SetRegionProgress { id: String, done: u32, total: u32 },
}

/// The most bytes of one log line a mod queues; a longer one is cut.
pub const MAX_LOG_BYTES: usize = 1024;

/// A line in the mod's own log.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum LogCommand {
    Info(String),
    Warn(String),
}

wire_tag!(SoundScope { Everywhere = 0, NetworkConstruction = 1, Demolition = 2, Zoning = 3 });
wire_enum!(AudioCommand { 0 => SuppressSounds { ids, scope } });
wire_enum!(ToolRef {
    0 => PlopLot { lot },
    1 => Network { kind, puzzle_piece },
    2 => Flora { flora },
    3 => Prop { prop },
    4 => Zone { zone },
    5 => Query,
    6 => Bulldoze,
});
wire_enum!(ToolCommand { 0 => Arm(tool), 1 => Disarm });
wire_enum!(ResourceCommand {
    0 => PatchExemplar { target, edits },
    1 => RegisterBuildingStyle { id, name },
    2 => RegisterOrdinance { exemplar },
    3 => RegisterQueryToken { token },
    4 => SetScriptGlobal { name, value },
});
wire_enum!(UiCommand {
    0 => RegisterPanel(panel),
    1 => RegisterHud(hud),
    2 => RegisterToolbarButton(button),
    3 => RegisterKeybinding(binding),
    4 => SetPanelOpen { id, open },
    5 => SetValue { panel_id, widget_id, value },
    6 => ShowToast { text, seconds },
    7 => SetSetting { key, value },
    8 => SetWidgets { panel_id, tab_id, widgets },
    9 => UpdateWidget { panel_id, widget },
    10 => ClearWidgets { panel_id, tab_id },
    11 => RegisterKeyConfig { tgi },
    12 => RegisterRegionButton { id, label, enabled },
    13 => ShowConfirm { id, text },
    14 => SetRegionProgress { id, done, total },
});
wire_enum!(LogCommand { 0 => Info(line), 1 => Warn(line) });

/// A name other game files refer to: 1..=64 ASCII letters, digits and `_`.
fn identifier(what: &str, text: &str) -> Result<(), String> {
    if text.is_empty() || text.len() > MAX_ID_BYTES || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(format!("{what} must be 1..={MAX_ID_BYTES} ASCII letters, digits or '_'"));
    }
    Ok(())
}

impl AudioCommand {
    /// Whether the host takes the command.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        let AudioCommand::SuppressSounds { ids, .. } = self;
        if ids.len() > MAX_SOUND_IDS {
            return Err(format!("over {MAX_SOUND_IDS} sound ids"));
        }
        Ok(())
    }
}

impl ResourceCommand {
    /// Whether the host takes the command.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            ResourceCommand::PatchExemplar { edits, .. } => {
                if edits.is_empty() || edits.len() > MAX_PROPERTY_EDITS {
                    return Err(format!("a patch holds 1..={MAX_PROPERTY_EDITS} edits"));
                }
                edits.iter().try_for_each(PropertyEdit::check)
            }
            ResourceCommand::RegisterBuildingStyle { name, .. } => {
                if name.is_empty() || name.len() > MAX_TEXT_BYTES {
                    return Err(format!("a style name is 1..={MAX_TEXT_BYTES} bytes"));
                }
                Ok(())
            }
            ResourceCommand::RegisterQueryToken { token } => identifier("a query token", token),
            ResourceCommand::SetScriptGlobal { name, value } => {
                identifier("a script global", name)?;
                match value {
                    SettingValue::Text(text) if text.len() > MAX_TEXT_BYTES => {
                        Err(format!("a script text is over {MAX_TEXT_BYTES} bytes"))
                    }
                    SettingValue::Float(number) if !number.is_finite() => Err("a value is not a number".to_owned()),
                    _ => Ok(()),
                }
            }
            ResourceCommand::RegisterOrdinance { .. } => Ok(()),
        }
    }
}

impl UiCommand {
    /// Whether the host takes the command, as far as the command alone can say: specs and widgets within the UI
    /// bounds, a toast and a setting value that are numbers.
    ///
    /// # Errors
    /// Why it is refused.
    pub fn check(&self) -> Result<(), String> {
        match self {
            UiCommand::RegisterPanel(panel) => panel.check(),
            UiCommand::RegisterHud(hud) => hud.check(),
            UiCommand::RegisterToolbarButton(button) => button.check(),
            UiCommand::RegisterKeybinding(binding) => binding.check(),
            UiCommand::SetWidgets { widgets, .. } => {
                if widgets.len() > MAX_WIDGETS {
                    return Err(format!("over {MAX_WIDGETS} widgets"));
                }
                widgets.iter().try_for_each(UiWidget::check)
            }
            UiCommand::UpdateWidget { widget, .. } => widget.check(),
            UiCommand::RegisterRegionButton { id, label, .. } => {
                check_id("a region button", id)?;
                check_text("a region button label", label)
            }
            UiCommand::ShowConfirm { id, text } => {
                check_id("a confirmation", id)?;
                check_text("a confirmation text", text)
            }
            UiCommand::SetRegionProgress { id, done, total } => {
                check_id("a region task", id)?;
                if done > total {
                    return Err(format!("a progress of {done} is past its total of {total}"));
                }
                Ok(())
            }
            UiCommand::RegisterKeyConfig { .. }
            | UiCommand::SetPanelOpen { .. }
            | UiCommand::SetValue { .. }
            | UiCommand::ShowToast { .. }
            | UiCommand::SetSetting { .. }
            | UiCommand::ClearWidgets { .. } => Ok(()),
        }
    }
}

impl LogCommand {
    /// The line, cut to [`MAX_LOG_BYTES`] on a character boundary.
    #[must_use]
    pub fn line(&self) -> &str {
        let (LogCommand::Info(line) | LogCommand::Warn(line)) = self;
        let mut end = line.len().min(MAX_LOG_BYTES);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        &line[..end]
    }
}
