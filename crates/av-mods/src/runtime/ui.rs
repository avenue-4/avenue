//! The declarative in-game UI the running mods registered (`UiCommand::RegisterPanel` and friends, the `ui`
//! capability), the cheat codes they registered, the cursor capture and the toasts waiting to be shown.
//!
//! This exists only in Avenue: the original has no mod API. The game reads [`UiState`] through
//! `Mods::ui_state` and renders it on top of its own UI, re-reading only when
//! [`UiState::revision`] moved; what the player does with an element comes back as a [`UiInput`]
//! through `Mods::ui_input`, which updates the element here and tells its owner (`Hook::UiAction`).
//! Everything a mod registered goes when the mod is disabled or unloaded.

use avenue_mod_api::ui::{
    self, HudSpec, KeybindingSpec, MAX_CHEATS, MAX_HUDS, MAX_KEYBINDINGS, MAX_PANELS, MAX_PENDING_TOASTS,
    MAX_TOOLBAR_BUTTONS, PanelSpec, ToolbarButtonSpec, UiWidget,
};
use avenue_mod_api::{SettingValue, Tgi, UiActionEvent, UiCommand};

use crate::id::ModId;

/// Something a mod registered, with the mod that owns it.
#[derive(Clone, Debug, PartialEq)]
pub struct Owned<T> {
    pub owner: ModId,
    pub spec: T,
}

/// A cheat code a mod registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheatSpec {
    pub code: String,
    pub help: String,
}

/// A toast waiting for the game to show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub owner: ModId,
    pub text: String,
    /// Already pulled into `avenue_mod_api::ui::TOAST_SECONDS`.
    pub seconds: f32,
}

/// What the player did with one element of a mod's in-game UI, as the game that drew it reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiInput {
    /// A click on a toolbar button.
    ToolbarButton { id: String },
    /// The key of a key binding went down.
    Keybinding { id: String },
    /// A click on a panel's close button.
    ClosePanel { panel: String },
    /// A click on one of a panel's tabs.
    SelectTab { panel: String, tab: String },
    /// A click on a button of a panel.
    Button { panel: String, widget: String },
    /// A click on a toggle of a panel: it flips.
    Toggle { panel: String, widget: String },
    /// A slider of a panel moved by `steps` of its step (negative: down).
    Slider { panel: String, widget: String, steps: i32 },
    /// The player committed a line in a text input.
    TextCommitted { panel: String, widget: String, text: String },
    /// The player picked an option of a choice.
    ChoicePicked { panel: String, widget: String, index: u16 },
    /// The player clicked a row of a table.
    RowClicked { panel: String, widget: String, row: u32 },
}

/// The v0.2 controls of one tab of a panel.
#[derive(Clone, Debug, PartialEq)]
pub struct TabWidgets {
    pub panel_id: String,
    pub tab_id: String,
    pub widgets: Vec<UiWidget>,
}

/// The steps a slider with no step of its own (`step` 0) has from one end to the other.
const SLIDER_DEFAULT_STEPS: f64 = 20.0;

/// A slider's value after `steps` of its step, on the step grid counted from `min` and inside `min..=max`.
fn slider_moved(min: f32, max: f32, step: f32, value: f32, steps: i32) -> f32 {
    let (lo, hi) = (f64::from(min), f64::from(max));
    let step = if step > 0.0 { f64::from(step) } else { (hi - lo) / SLIDER_DEFAULT_STEPS };
    if step <= 0.0 {
        return min;
    }
    let notch = ((f64::from(value) - lo) / step + f64::from(steps)).round();
    #[expect(clippy::cast_possible_truncation, reason = "a slider value is an f32; the range clamps it")]
    let moved = (lo + notch * step) as f32;
    moved.clamp(min, max)
}

fn action(id: String, value: Option<SettingValue>) -> UiActionEvent {
    UiActionEvent { action: ui::action_id(&id), id, value, scope: avenue_mod_api::Scope::City }
}

/// API 1.1: a button of a mod on the region screen; pressing it sends `RegionButtonPressed` to the mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionButtonSpec {
    pub id: String,
    pub label: String,
    pub enabled: bool,
}

/// API 1.1: a yes-or-no question a mod asks the player; the answer comes back as `ConfirmAnswered`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmSpec {
    pub id: String,
    pub text: String,
}

/// API 1.1: the progress of a mod's region task: `done` of `total` steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionProgress {
    pub id: String,
    pub done: u32,
    pub total: u32,
}

/// The most key configuration files one mod may add.
pub const MAX_KEY_CONFIGS: usize = 8;
/// The most region-screen buttons one mod may have.
pub const MAX_REGION_BUTTONS: usize = 8;
/// The most questions waiting for the player; the oldest is dropped past it.
pub const MAX_PENDING_CONFIRMS: usize = 8;
/// The most region tasks with a progress one mod may show.
pub const MAX_REGION_TASKS: usize = 8;

/// The mods' in-game UI. Each list keeps registration order (a replaced element keeps its place).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiState {
    panels: Vec<Owned<PanelSpec>>,
    huds: Vec<Owned<HudSpec>>,
    toolbar: Vec<Owned<ToolbarButtonSpec>>,
    keybindings: Vec<Owned<KeybindingSpec>>,
    cheats: Vec<Owned<CheatSpec>>,
    extra: Vec<Owned<TabWidgets>>,
    toasts: Vec<Toast>,
    cursor_capture: Option<ModId>,
    key_configs: Vec<Owned<Tgi>>,
    region_buttons: Vec<Owned<RegionButtonSpec>>,
    confirms: Vec<Owned<ConfirmSpec>>,
    progress: Vec<Owned<RegionProgress>>,
    revision: u64,
}

/// Adds `spec` under `owner`, or replaces the owner's element with the same id; refused past `cap` per mod.
fn upsert<T>(
    list: &mut Vec<Owned<T>>,
    owner: &ModId,
    spec: T,
    id_of: impl Fn(&T) -> &str,
    cap: usize,
    what: &str,
) -> Result<(), String> {
    let id = id_of(&spec).to_owned();
    if let Some(entry) = list.iter_mut().find(|entry| entry.owner == *owner && id_of(&entry.spec) == id) {
        entry.spec = spec;
        return Ok(());
    }
    if list.iter().filter(|entry| entry.owner == *owner).count() >= cap {
        return Err(format!("the {what} {id} was dropped: a mod may have at most {cap}"));
    }
    list.push(Owned { owner: owner.clone(), spec });
    Ok(())
}

/// Sets a widget's value from a `SettingValue` of the matching kind; `Err` says why it does not fit.
fn set_widget(widget: &mut UiWidget, value: SettingValue) -> Result<(), String> {
    match (widget, value) {
        (UiWidget::Label { text, .. }, SettingValue::Text(new)) => *text = ui::fit_text(&new).to_owned(),
        (UiWidget::Button { label, .. }, SettingValue::Text(new)) => *label = ui::fit_text(&new).to_owned(),
        (UiWidget::Toggle { value, .. }, SettingValue::Bool(new)) => *value = new,
        (UiWidget::Slider { value, min, max, .. }, SettingValue::Float(new)) if new.is_finite() => {
            #[expect(clippy::cast_possible_truncation, reason = "a slider value is an f32; the range clamps it")]
            let new = new as f32;
            *value = new.clamp(*min, *max);
        }
        (UiWidget::Slider { value, min, max, .. }, SettingValue::Int(new)) => {
            #[expect(clippy::cast_precision_loss, reason = "a slider value is an f32; the range clamps it")]
            let new = new as f32;
            *value = new.clamp(*min, *max);
        }
        (widget, value) => return Err(format!("{value:?} does not fit the widget {:?}", widget.id())),
    }
    Ok(())
}

impl UiState {
    /// Goes up by one on every change the game draws (not on a toast: those are taken with `Mods::take_toasts`).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn panels(&self) -> &[Owned<PanelSpec>] {
        &self.panels
    }

    #[must_use]
    pub fn huds(&self) -> &[Owned<HudSpec>] {
        &self.huds
    }

    #[must_use]
    pub fn toolbar_buttons(&self) -> &[Owned<ToolbarButtonSpec>] {
        &self.toolbar
    }

    #[must_use]
    pub fn keybindings(&self) -> &[Owned<KeybindingSpec>] {
        &self.keybindings
    }

    #[must_use]
    pub fn cheats(&self) -> &[Owned<CheatSpec>] {
        &self.cheats
    }

    /// The widgets `UiCommand::SetWidgets` added, shown after the registered ones of their tab.
    #[must_use]
    pub fn extra_widgets(&self) -> &[Owned<TabWidgets>] {
        &self.extra
    }

    /// `Command::Ui`, after the command's own check.
    pub(crate) fn apply_widgets(&mut self, owner: &ModId, command: UiCommand) -> Result<(), String> {
        match command {
            UiCommand::SetWidgets { panel_id, tab_id, widgets } => {
                let panel = self.panel_mut(owner, &panel_id).ok_or_else(|| format!("no panel {panel_id}"))?;
                if !panel.tabs.iter().any(|tab| tab.id == tab_id) {
                    return Err(format!("the panel {panel_id} has no tab {tab_id}"));
                }
                self.drop_tab(owner, &panel_id, &tab_id);
                let spec = TabWidgets { panel_id, tab_id, widgets };
                self.extra.push(Owned { owner: owner.clone(), spec });
            }
            UiCommand::UpdateWidget { panel_id, widget } => {
                let id = widget.id().ok_or_else(|| "a control without an id cannot be updated".to_owned())?.to_owned();
                let found = self
                    .control_mut(owner, &panel_id, &id)
                    .ok_or_else(|| format!("the panel {panel_id} has no control {id}"))?;
                *found = *widget;
            }
            UiCommand::ClearWidgets { panel_id, tab_id } => self.drop_tab(owner, &panel_id, &tab_id),
            _ => return Err("not a widget command".to_owned()),
        }
        self.bump();
        Ok(())
    }

    fn drop_tab(&mut self, owner: &ModId, panel: &str, tab: &str) {
        self.extra.retain(|entry| entry.owner != *owner || entry.spec.panel_id != panel || entry.spec.tab_id != tab);
    }

    fn control_mut(&mut self, owner: &ModId, panel: &str, id: &str) -> Option<&mut UiWidget> {
        self.extra
            .iter_mut()
            .filter(|entry| entry.owner == *owner && entry.spec.panel_id == panel)
            .flat_map(|entry| &mut entry.spec.widgets)
            .find(|control| control.id() == Some(id))
    }

    /// The toasts not taken yet, oldest first.
    #[must_use]
    pub fn pending_toasts(&self) -> &[Toast] {
        &self.toasts
    }

    /// The mod that holds the cursor captured (locked and hidden); `None` when nobody does.
    #[must_use]
    pub fn cursor_capture(&self) -> Option<&ModId> {
        self.cursor_capture.as_ref()
    }

    /// The mod that registered `code` (cheat codes compare without case, as the game's cheat box does).
    #[must_use]
    pub fn cheat_owner(&self, code: &str) -> Option<&Owned<CheatSpec>> {
        self.cheats.iter().find(|cheat| cheat.spec.code.eq_ignore_ascii_case(code))
    }

    fn bump(&mut self) {
        self.revision += 1;
    }

    pub(crate) fn register_panel(&mut self, owner: &ModId, panel: PanelSpec) -> Result<(), String> {
        panel.check()?;
        upsert(&mut self.panels, owner, panel, |p| &p.id, MAX_PANELS, "panel")?;
        self.bump();
        Ok(())
    }

    pub(crate) fn register_hud(&mut self, owner: &ModId, hud: HudSpec) -> Result<(), String> {
        hud.check()?;
        upsert(&mut self.huds, owner, hud, |h| &h.id, MAX_HUDS, "HUD element")?;
        self.bump();
        Ok(())
    }

    pub(crate) fn register_toolbar_button(&mut self, owner: &ModId, button: ToolbarButtonSpec) -> Result<(), String> {
        button.check()?;
        upsert(&mut self.toolbar, owner, button, |b| &b.id, MAX_TOOLBAR_BUTTONS, "toolbar button")?;
        self.bump();
        Ok(())
    }

    pub(crate) fn register_keybinding(&mut self, owner: &ModId, binding: KeybindingSpec) -> Result<(), String> {
        binding.check()?;
        upsert(&mut self.keybindings, owner, binding, |k| &k.id, MAX_KEYBINDINGS, "key binding")?;
        self.bump();
        Ok(())
    }

    pub(crate) fn register_cheat(&mut self, owner: &ModId, code: String, help: String) -> Result<(), String> {
        ui::check_cheat(&code, &help)?;
        if let Some(other) = self.cheat_owner(&code).filter(|cheat| cheat.owner != *owner) {
            return Err(format!("the cheat code {code} was dropped: {} registered it first", other.owner));
        }
        // Same code again (any case) by the same mod: replaced in place.
        if let Some(entry) =
            self.cheats.iter_mut().find(|entry| entry.owner == *owner && entry.spec.code.eq_ignore_ascii_case(&code))
        {
            entry.spec = CheatSpec { code, help };
        } else if self.cheats.iter().filter(|entry| entry.owner == *owner).count() >= MAX_CHEATS {
            return Err(format!("the cheat code {code} was dropped: a mod may have at most {MAX_CHEATS}"));
        } else {
            self.cheats.push(Owned { owner: owner.clone(), spec: CheatSpec { code, help } });
        }
        self.bump();
        Ok(())
    }

    pub(crate) fn set_panel_open(&mut self, owner: &ModId, id: &str, open: bool) -> Result<(), String> {
        let panel = self
            .panels
            .iter_mut()
            .find(|entry| entry.owner == *owner && entry.spec.id == id)
            .ok_or_else(|| format!("the mod has no panel {id}; SetPanelOpen was dropped"))?;
        if panel.spec.open != open {
            panel.spec.open = open;
            self.bump();
        }
        Ok(())
    }

    /// Sets a widget of one of the owner's panels, or else of one of its HUD elements, with that id.
    pub(crate) fn update_widget(
        &mut self,
        owner: &ModId,
        panel_id: &str,
        widget_id: &str,
        value: SettingValue,
    ) -> Result<(), String> {
        let widget = if let Some(panel) =
            self.panels.iter_mut().find(|entry| entry.owner == *owner && entry.spec.id == panel_id)
        {
            panel.spec.widget_mut(widget_id)
        } else if let Some(hud) = self.huds.iter_mut().find(|entry| entry.owner == *owner && entry.spec.id == panel_id)
        {
            hud.spec.widget_mut(widget_id)
        } else {
            return Err(format!("the mod has no panel or HUD element {panel_id}; UpdateWidget was dropped"));
        };
        let widget = widget.ok_or_else(|| format!("{panel_id} has no widget {widget_id}; UpdateWidget was dropped"))?;
        set_widget(widget, value).map_err(|why| format!("UpdateWidget {panel_id}/{widget_id} was dropped: {why}"))?;
        self.bump();
        Ok(())
    }

    /// The key binding a key press with exactly these modifiers fires: the first one registered.
    #[must_use]
    pub fn keybinding_for(&self, key: u32, modifiers: u32) -> Option<&Owned<KeybindingSpec>> {
        self.keybindings.iter().find(|binding| binding.spec.key == key && binding.spec.modifiers == modifiers)
    }

    /// Applies what the player did with one of `owner`'s elements (a toggle flips, a slider steps inside its range,
    /// a closed panel is closed) and gives the `UiAction` its owner gets: the element's id for a toolbar button or a
    /// key binding, `panel/widget` with the new value for a control, the panel's id with `Bool(false)` for its close
    /// button and with `Text(tab id)` for a tab. `None`, with nothing changed, when the owner has no such element
    /// (the mod replaced it between the draw and the click).
    pub(crate) fn input(&mut self, owner: &ModId, input: &UiInput) -> Option<UiActionEvent> {
        let event = match input {
            UiInput::ToolbarButton { id } => {
                self.toolbar.iter().find(|entry| entry.owner == *owner && entry.spec.id == *id)?;
                return Some(action(id.clone(), None));
            }
            UiInput::Keybinding { id } => {
                self.keybindings.iter().find(|entry| entry.owner == *owner && entry.spec.id == *id)?;
                return Some(action(id.clone(), None));
            }
            UiInput::ClosePanel { panel } => {
                self.panel_mut(owner, panel)?.open = false;
                action(panel.clone(), Some(SettingValue::Bool(false)))
            }
            UiInput::SelectTab { panel, tab } => {
                self.panel_mut(owner, panel)?.tabs.iter().find(|entry| entry.id == *tab)?;
                return Some(action(panel.clone(), Some(SettingValue::Text(tab.clone()))));
            }
            UiInput::Button { panel, widget } => {
                let UiWidget::Button { .. } = self.panel_mut(owner, panel)?.widget_mut(widget)? else { return None };
                return Some(action(format!("{panel}/{widget}"), None));
            }
            UiInput::Toggle { panel, widget } => {
                let UiWidget::Toggle { value, .. } = self.panel_mut(owner, panel)?.widget_mut(widget)? else {
                    return None;
                };
                *value = !*value;
                action(format!("{panel}/{widget}"), Some(SettingValue::Bool(*value)))
            }
            UiInput::Slider { panel, widget, steps } => {
                let UiWidget::Slider { value, min, max, step, .. } =
                    self.panel_mut(owner, panel)?.widget_mut(widget)?
                else {
                    return None;
                };
                *value = slider_moved(*min, *max, *step, *value, *steps);
                action(format!("{panel}/{widget}"), Some(SettingValue::Float(f64::from(*value))))
            }
            UiInput::TextCommitted { panel, widget, text } => {
                let UiWidget::TextInput { value, max_len, .. } = self.control_mut(owner, panel, widget)? else {
                    return None;
                };
                if text.len() > usize::from(*max_len) {
                    return None;
                }
                value.clone_from(text);
                action(format!("{panel}/{widget}"), Some(SettingValue::Text(text.clone())))
            }
            UiInput::ChoicePicked { panel, widget, index } => {
                let UiWidget::Choice { options, selected, .. } = self.control_mut(owner, panel, widget)? else {
                    return None;
                };
                if usize::from(*index) >= options.len() {
                    return None;
                }
                *selected = *index;
                action(format!("{panel}/{widget}"), Some(SettingValue::Int(i64::from(*index))))
            }
            UiInput::RowClicked { panel, widget, row } => {
                let UiWidget::Table { rows, .. } = self.control_mut(owner, panel, widget)? else { return None };
                if usize::try_from(*row).map_or(true, |row| row >= rows.len()) {
                    return None;
                }
                action(format!("{panel}/{widget}"), Some(SettingValue::Int(i64::from(*row))))
            }
        };
        self.bump();
        Some(event)
    }

    fn panel_mut(&mut self, owner: &ModId, id: &str) -> Option<&mut PanelSpec> {
        self.panels.iter_mut().find(|entry| entry.owner == *owner && entry.spec.id == id).map(|entry| &mut entry.spec)
    }

    /// Queues a toast; `seconds` was already clamped. The oldest is dropped past `MAX_PENDING_TOASTS`.
    pub(crate) fn push_toast(&mut self, owner: &ModId, text: &str, seconds: f32) {
        if self.toasts.len() >= MAX_PENDING_TOASTS {
            self.toasts.remove(0);
        }
        self.toasts.push(Toast { owner: owner.clone(), text: ui::fit_text(text).to_owned(), seconds });
    }

    pub(crate) fn take_toasts(&mut self) -> Vec<Toast> {
        std::mem::take(&mut self.toasts)
    }

    /// The key configuration files the mods added to those the city view loads, in registration order.
    #[must_use]
    pub fn key_configs(&self) -> &[Owned<Tgi>] {
        &self.key_configs
    }

    /// The mods' buttons on the region screen, in registration order.
    #[must_use]
    pub fn region_buttons(&self) -> &[Owned<RegionButtonSpec>] {
        &self.region_buttons
    }

    /// The questions waiting for the player, oldest first.
    #[must_use]
    pub fn pending_confirms(&self) -> &[Owned<ConfirmSpec>] {
        &self.confirms
    }

    /// The questions waiting for the player, taken by the game that shows them.
    pub fn take_confirms(&mut self) -> Vec<Owned<ConfirmSpec>> {
        let taken = std::mem::take(&mut self.confirms);
        if !taken.is_empty() {
            self.bump();
        }
        taken
    }

    /// Takes `owner`'s question `id` off the pending list, as the player answered it; `false` when no such question
    /// of that owner is waiting (already answered, dropped, or another mod's).
    pub(crate) fn answer_confirm(&mut self, owner: &str, id: &str) -> bool {
        let Some(at) = self.confirms.iter().position(|entry| entry.owner.as_str() == owner && entry.spec.id == id)
        else {
            return false;
        };
        self.confirms.remove(at);
        self.bump();
        true
    }

    /// Whether `owner` has a region button `id` the player can press (registered and enabled).
    #[must_use]
    pub fn has_region_button(&self, owner: &str, id: &str) -> bool {
        self.region_buttons
            .iter()
            .any(|entry| entry.owner.as_str() == owner && entry.spec.id == id && entry.spec.enabled)
    }

    /// The progress of the mods' region tasks.
    #[must_use]
    pub fn region_progress(&self) -> &[Owned<RegionProgress>] {
        &self.progress
    }

    /// Adds a key configuration file of `owner` (the same one twice is kept once).
    pub(crate) fn register_key_config(&mut self, owner: &ModId, tgi: Tgi) -> Result<(), String> {
        if self.key_configs.iter().any(|entry| entry.owner == *owner && entry.spec == tgi) {
            return Ok(());
        }
        if self.key_configs.iter().filter(|entry| entry.owner == *owner).count() >= MAX_KEY_CONFIGS {
            return Err(format!("a mod may add at most {MAX_KEY_CONFIGS} key configurations"));
        }
        self.key_configs.push(Owned { owner: owner.clone(), spec: tgi });
        self.bump();
        Ok(())
    }

    /// Adds a region-screen button of `owner`, or replaces the one with the same id.
    pub(crate) fn register_region_button(&mut self, owner: &ModId, button: RegionButtonSpec) -> Result<(), String> {
        upsert(&mut self.region_buttons, owner, button, |b| &b.id, MAX_REGION_BUTTONS, "region button")?;
        self.bump();
        Ok(())
    }

    /// Queues a question for the player; the oldest is dropped past [`MAX_PENDING_CONFIRMS`].
    pub(crate) fn push_confirm(&mut self, owner: &ModId, confirm: ConfirmSpec) {
        if self.confirms.len() >= MAX_PENDING_CONFIRMS {
            self.confirms.remove(0);
        }
        self.confirms.push(Owned { owner: owner.clone(), spec: confirm });
        self.bump();
    }

    /// Shows the progress of a region task of `owner`, replacing the task's earlier one.
    pub(crate) fn set_region_progress(&mut self, owner: &ModId, progress: RegionProgress) -> Result<(), String> {
        upsert(&mut self.progress, owner, progress, |p| &p.id, MAX_REGION_TASKS, "region task")?;
        self.bump();
        Ok(())
    }

    /// Captures the cursor for `owner`, or gives it back. A mod cannot release another mod's capture; a capture
    /// while another mod holds it takes it over (the latest asker wins, as with the free camera).
    pub(crate) fn set_cursor_capture(&mut self, owner: &ModId, on: bool) {
        let before = self.cursor_capture.clone();
        if on {
            self.cursor_capture = Some(owner.clone());
        } else if self.cursor_capture.as_ref() == Some(owner) {
            self.cursor_capture = None;
        }
        if before != self.cursor_capture {
            self.bump();
        }
    }

    /// Removes everything a mod that is going away registered, its pending toasts and its cursor capture. Returns
    /// whether anything changed.
    pub(crate) fn release(&mut self, id: &ModId) -> bool {
        let before = (
            self.panels.len(),
            self.huds.len(),
            self.toolbar.len(),
            self.keybindings.len(),
            self.cheats.len(),
            self.toasts.len(),
            self.extra.len(),
            self.key_configs.len() + self.region_buttons.len() + self.confirms.len() + self.progress.len(),
        );
        self.panels.retain(|entry| entry.owner != *id);
        self.huds.retain(|entry| entry.owner != *id);
        self.toolbar.retain(|entry| entry.owner != *id);
        self.keybindings.retain(|entry| entry.owner != *id);
        self.cheats.retain(|entry| entry.owner != *id);
        self.extra.retain(|entry| entry.owner != *id);
        self.toasts.retain(|toast| toast.owner != *id);
        self.key_configs.retain(|entry| entry.owner != *id);
        self.region_buttons.retain(|entry| entry.owner != *id);
        self.confirms.retain(|entry| entry.owner != *id);
        self.progress.retain(|entry| entry.owner != *id);
        let captured = self.cursor_capture.as_ref() == Some(id);
        if captured {
            self.cursor_capture = None;
        }
        let after = (
            self.panels.len(),
            self.huds.len(),
            self.toolbar.len(),
            self.keybindings.len(),
            self.cheats.len(),
            self.toasts.len(),
            self.extra.len(),
            self.key_configs.len() + self.region_buttons.len() + self.confirms.len() + self.progress.len(),
        );
        let changed = captured || before != after;
        if changed {
            self.bump();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::ui::TabSpec;

    use super::*;

    fn id(name: &str) -> ModId {
        ModId::new(name).expect("a valid id")
    }

    fn panel(name: &str) -> PanelSpec {
        PanelSpec {
            id: name.to_owned(),
            title: "T".to_owned(),
            tabs: vec![TabSpec {
                id: "main".to_owned(),
                title: "Main".to_owned(),
                widgets: vec![
                    UiWidget::Label { id: "l".to_owned(), text: String::new() },
                    UiWidget::Row(vec![
                        UiWidget::Toggle { id: "t".to_owned(), label: String::new(), value: false },
                        UiWidget::Slider {
                            id: "s".to_owned(),
                            label: String::new(),
                            min: 0.0,
                            max: 2.0,
                            step: 0.5,
                            value: 1.0,
                        },
                    ]),
                ],
            }],
            width: 100,
            height: 100,
            open: false,
        }
    }

    #[test]
    fn panels_are_replaced_by_id_and_capped_per_mod() {
        let (a, b) = (id("ui_a"), id("ui_b"));
        let mut ui = UiState::default();
        ui.register_panel(&a, panel("p")).unwrap();
        ui.register_panel(&a, PanelSpec { title: "New".to_owned(), ..panel("p") }).unwrap();
        assert_eq!(ui.panels().len(), 1);
        assert_eq!(ui.panels()[0].spec.title, "New");
        for n in 1..MAX_PANELS {
            ui.register_panel(&a, panel(&format!("p{n}"))).unwrap();
        }
        assert!(ui.register_panel(&a, panel("over")).is_err());
        // Another mod has its own cap and may reuse the id.
        ui.register_panel(&b, panel("p")).unwrap();
        assert_eq!(ui.panels().len(), MAX_PANELS + 1);
    }

    #[test]
    fn widgets_update_by_kind_and_sliders_clamp() {
        let a = id("ui_a");
        let mut ui = UiState::default();
        ui.register_panel(&a, panel("p")).unwrap();
        let before = ui.revision();
        ui.update_widget(&a, "p", "l", SettingValue::Text("hi".to_owned())).unwrap();
        ui.update_widget(&a, "p", "t", SettingValue::Bool(true)).unwrap();
        ui.update_widget(&a, "p", "s", SettingValue::Float(9.0)).unwrap();
        assert_eq!(ui.revision(), before + 3);
        assert!(ui.update_widget(&a, "p", "t", SettingValue::Int(1)).is_err());
        assert!(ui.update_widget(&a, "p", "s", SettingValue::Float(f64::NAN)).is_err());
        assert!(ui.update_widget(&a, "p", "nope", SettingValue::Bool(true)).is_err());
        assert!(ui.update_widget(&id("ui_b"), "p", "t", SettingValue::Bool(true)).is_err(), "not the owner");
        let widgets = &ui.panels()[0].spec.tabs[0].widgets;
        assert_eq!(widgets[0], UiWidget::Label { id: "l".to_owned(), text: "hi".to_owned() });
        let UiWidget::Row(row) = &widgets[1] else { panic!("a row") };
        assert!(matches!(row[0], UiWidget::Toggle { value: true, .. }));
        assert!(matches!(row[1], UiWidget::Slider { value: 2.0, .. }));
    }

    #[test]
    fn cheats_belong_to_the_first_mod_and_compare_without_case() {
        let (a, b) = (id("ui_a"), id("ui_b"));
        let mut ui = UiState::default();
        ui.register_cheat(&a, "Orbit".to_owned(), "spin".to_owned()).unwrap();
        assert!(ui.register_cheat(&b, "orbit".to_owned(), String::new()).is_err());
        ui.register_cheat(&a, "ORBIT".to_owned(), "faster".to_owned()).unwrap();
        assert_eq!(ui.cheats().len(), 1);
        assert_eq!(ui.cheat_owner("orbit").map(|c| c.owner.as_str()), Some("ui_a"));
        assert_eq!(ui.cheat_owner("other"), None);
    }

    #[test]
    fn the_cursor_capture_is_released_only_by_its_owner_or_on_release() {
        let (a, b) = (id("ui_a"), id("ui_b"));
        let mut ui = UiState::default();
        ui.set_cursor_capture(&a, true);
        ui.set_cursor_capture(&b, false);
        assert_eq!(ui.cursor_capture(), Some(&a));
        assert!(!ui.release(&b));
        assert!(ui.release(&a));
        assert_eq!(ui.cursor_capture(), None);
    }

    #[test]
    fn a_slider_steps_on_its_grid_and_stays_in_its_range() {
        assert_eq!(slider_moved(16.0, 4096.0, 16.0, 2048.0, 1), 2064.0);
        assert_eq!(slider_moved(16.0, 4096.0, 16.0, 2050.0, -1), 2032.0, "back on the grid");
        assert_eq!(slider_moved(16.0, 4096.0, 16.0, 4096.0, 3), 4096.0);
        assert_eq!(slider_moved(16.0, 4096.0, 16.0, 16.0, -1), 16.0);
        // No step of its own: a twentieth of the range.
        assert_eq!(slider_moved(0.0, 10.0, 0.0, 5.0, 1), 5.5);
        assert_eq!(slider_moved(3.0, 3.0, 0.0, 3.0, 1), 3.0, "an empty range does not move");
    }

    #[test]
    fn toasts_are_bounded_and_taken_once() {
        let a = id("ui_a");
        let mut ui = UiState::default();
        for n in 0..=MAX_PENDING_TOASTS {
            ui.push_toast(&a, &format!("t{n}"), 1.0);
        }
        assert_eq!(ui.pending_toasts().len(), MAX_PENDING_TOASTS);
        assert_eq!(ui.pending_toasts()[0].text, "t1");
        assert_eq!(ui.take_toasts().len(), MAX_PENDING_TOASTS);
        assert!(ui.take_toasts().is_empty());
    }
}
