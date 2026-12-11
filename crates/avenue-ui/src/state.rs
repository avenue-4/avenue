//! The state the game shows to the UI: one typed snapshot per frame, and the shallow diff between two of them.
//!
//! Templates read the snapshot through its JSON form (`funds.balance`, `city.name`, `rci.residential`); the keys
//! are camelCase and are the public schema a theme is written against. Adding a key is compatible; renaming or
//! removing one is a breaking change of the theme API.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Map;
pub use serde_json::Value;

/// The city itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CityState {
    pub name: String,
    pub population: i64,
    /// `god`, `mayor` or `mysim`.
    pub mode: String,
    /// The city has been founded (named, with a mayor). Before that only God mode's land, weather and disaster tools
    /// apply: a theme hides what reads the city (funds, population, demand, the mayor's views) and offers the way to
    /// found it, `call('city.setMode', 'mayor')`, which opens the game's own Establish City dialog.
    pub established: bool,
    /// The mayor rating, 0..=100.
    pub rating: i32,
    /// How much the population changed last month.
    pub growth: i64,
    /// The city cannot be saved: leaving it discards what was changed.
    pub save_disabled: bool,
}

/// The treasury.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FundsState {
    pub balance: i64,
    pub monthly_income: i64,
    pub monthly_expense: i64,
    /// Income minus expense.
    pub monthly_net: i64,
}

/// The simulation date.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DateState {
    pub year: i32,
    /// 1..=12.
    pub month: i32,
    pub day: i32,
    /// The date as the HUD shows it, e.g. `Mar 2004`.
    pub label: String,
}

/// The demand bars, each from -1 (no demand) to 1 (high demand).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RciState {
    pub residential: f32,
    pub commercial: f32,
    pub industrial: f32,
}

/// The city view's camera.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CameraState {
    /// 1 (farthest) to 6.
    pub zoom: i32,
    /// The quarter turn of the view, 0..=3.
    pub rotation: i32,
}

/// The tool under the cursor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolState {
    pub kind: String,
    pub id: String,
    pub name: String,
}

/// One line of a query card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueryRow {
    pub label: String,
    pub value: String,
    /// A level 0..=1 shown as a segment meter instead of the value.
    pub level: Option<f32>,
    /// `good` or `bad`: the meter's colour.
    pub tone: String,
}

/// What the query tool was last used on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct QueryTarget {
    pub title: String,
    pub kind: String,
    /// A short description under the title.
    pub sub: String,
    /// One line on how the thing is doing ("Fully occupied").
    pub status: String,
    pub rows: Vec<QueryRow>,
    /// Where the picked thing is on the screen, in logical pixels; the card stands over it. Both 0 when unknown.
    pub x: f32,
    pub y: f32,
}

/// The minimap picture the host draws into `<av-view name="minimap">`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MinimapState {
    pub available: bool,
    /// Changes whenever the picture does.
    pub revision: u32,
}

/// One opinion poll: how well the city does on a subject, 0..=1.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PollState {
    pub id: String,
    pub label: String,
    pub value: f32,
    /// Since last month: 1 better, -1 worse, 0 the same.
    pub trend: i32,
}

/// One line of the news ticker.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewsItem {
    pub title: String,
    pub urgent: bool,
    /// Good news (a reward, a deal made): themes may light it green.
    pub good: bool,
}

/// A button a mod adds to the toolbar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModButton {
    pub mod_id: String,
    pub action: String,
    /// The key's name: the key shows its icon, and the name heads its tooltip.
    pub label: String,
    /// What the key does, the tooltip's detail line; empty for none.
    pub tooltip: String,
    pub icon: String,
    pub active: bool,
}

/// A panel a mod describes with data alone (a title and rows), without a template of its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModPanel {
    pub mod_id: String,
    pub id: String,
    pub title: String,
    pub open: bool,
    pub rows: Vec<QueryRow>,
}

/// One control of a mod's panel, with the action a click on it sends back to the mod (`mod.action`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModWidget {
    /// `label`, `button`, `toggle`, `slider`, `separator`, `row` (its `children` side by side) or `heading` (a
    /// tab's title, when the panel has more than one tab).
    pub kind: String,
    /// What a click sends as the action: `<panel>/<widget>`; empty for what cannot be clicked.
    pub action: String,
    /// A label's text, or a control's caption.
    pub text: String,
    /// Whether a toggle is on.
    pub on: bool,
    /// A slider's value, range and step.
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub children: Vec<ModWidget>,
}

/// The controls of one mod panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModControls {
    /// The panel is a menu: it holds buttons alone and the mod has a key with the panel's id, so a theme may drop
    /// it from that key instead of showing a panel.
    pub menu: bool,
    pub widgets: Vec<ModWidget>,
}

/// A short message that goes away by itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Toast {
    pub id: String,
    /// `info`, `warn` or `error`.
    pub kind: String,
    pub text: String,
}

/// The tutorial's instruction window: a title, the text in paragraphs and the buttons that move the tutorial on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TutorialState {
    pub title: String,
    pub paragraphs: Vec<TutorialParagraph>,
    /// The answers, the primary one (the one that goes on) last.
    pub buttons: Vec<String>,
}

/// One paragraph of the tutorial's text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TutorialParagraph {
    pub text: String,
    /// The whole paragraph is set in bold.
    pub bold: bool,
}

/// A dialog that asks one question.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModalState {
    pub title: String,
    pub text: String,
    pub buttons: Vec<String>,
    /// The role of the advisor who asks (the face shown beside the text), or empty.
    pub advisor_role: String,
    /// The label of the dialog's check box, or empty when it has none.
    pub check: String,
    /// Whether the check box is checked.
    pub checked: bool,
}

/// One item of a build menu.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BuildItem {
    /// The tool's kind and id, as `tool.select` takes them.
    pub kind: String,
    pub id: String,
    pub label: String,
    /// The price as shown, e.g. `§10/tile`.
    pub cost: String,
    pub hotkey: String,
    /// The item's picture as a `game://` address the host serves, or empty.
    pub art: String,
    /// What the game says about the item (its tooltip text), or empty.
    pub hint: String,
    /// The game does not let the item be used now (a reward not earned yet, a limit reached...).
    pub locked: bool,
}

/// A group of items inside a build menu (Roads, Rail, Low density...).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BuildGroup {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub items: Vec<BuildItem>,
}

/// One build menu and the key that opens it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BuildCategory {
    pub id: String,
    pub label: String,
    pub icon: String,
    /// The city mode whose key bar holds this menu: `god`, `mayor` or `mysim`.
    pub mode: String,
    /// The groups sit side by side under captions instead of behind tabs (the zones).
    pub side_by_side: bool,
    /// Something new waits inside (a reward unlocked).
    pub fresh: bool,
    pub groups: Vec<BuildGroup>,
    /// What the mouse and keys do with this menu's tools.
    pub hints: Vec<KeyHint>,
}

/// One usage hint of a build menu: a key or a gesture and what it does.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyHint {
    pub key: String,
    pub text: String,
}

/// One line of the budget: a tax rate or a department's funding.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetLine {
    pub id: String,
    pub label: String,
    pub icon: String,
    /// `res`, `com` or `ind` for a tax line; empty otherwise.
    pub zone: String,
    /// The rate (percent) or the funding (percent of what is needed).
    pub value: f32,
    pub monthly: i64,
    /// Funded too low to work well.
    pub low: bool,
}

/// One loan the bank offers or the city owes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LoanState {
    pub id: String,
    pub amount: i64,
    pub term: String,
    pub payment: i64,
    /// The city owes this loan.
    pub taken: bool,
    /// What is left of it, as shown (`7 years left`).
    pub left: String,
}

/// The budget window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BudgetState {
    /// The fiscal period as shown.
    pub period: String,
    /// One tax line per zone (the overview).
    pub tax_groups: Vec<BudgetLine>,
    /// Every tax line, by zone and wealth.
    pub taxes: Vec<BudgetLine>,
    pub services: Vec<BudgetLine>,
    pub loans: Vec<LoanState>,
}

/// One advisor and what they have to say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AdvisorState {
    pub id: String,
    /// The face drawn for them: `assistant`, `finance`, `utilities`, `safety`, `health`, `transport`, `environment`.
    pub role: String,
    pub name: String,
    pub title: String,
    pub headline: String,
    pub text: String,
    /// The message is new.
    pub fresh: bool,
}

/// An advisor's message over the city.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoteState {
    pub id: String,
    /// The advisor who speaks (their id in `advisors`) and the face drawn.
    pub advisor: String,
    pub role: String,
    pub title: String,
    pub by: String,
    pub text: String,
    pub urgent: bool,
}

/// One bar of the detailed demand.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DemandBar {
    pub label: String,
    pub sub: String,
    /// -1..=1.
    pub value: f32,
}

/// The detailed demand of one zone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DemandGroup {
    /// `res`, `com` or `ind`.
    pub id: String,
    pub label: String,
    pub bars: Vec<DemandBar>,
}

/// One graph: its latest value and the months before.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GraphState {
    pub id: String,
    pub label: String,
    /// The latest value as shown.
    pub value: String,
    pub trend: i32,
    /// One value a month, oldest first, each 0..=1 of the graph's height.
    pub series: Vec<f32>,
}

/// One entry of a data view's legend.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LegendItem {
    pub label: String,
    /// A CSS colour.
    pub color: String,
}

/// One data view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DataView {
    pub id: String,
    pub label: String,
    pub note: String,
    pub legend: Vec<LegendItem>,
}

/// The data views and the one painted now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DataViewsState {
    /// The id of the view painted now, or empty.
    pub active: String,
    pub views: Vec<DataView>,
}

/// One neighbour city.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NeighborState {
    pub id: String,
    pub name: String,
    pub detail: String,
    /// The deal as shown, or empty when there is none.
    pub deal: String,
    pub monthly: i64,
}

/// The neighbours and their deals.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NeighborsState {
    pub cities: Vec<NeighborState>,
    /// Every deal together, a month.
    pub monthly: i64,
}

/// The radio.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RadioState {
    pub station: String,
    pub track: String,
    pub playing: bool,
}

/// One Sim the player follows in MySim mode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MySimState {
    pub id: String,
    pub name: String,
    pub detail: String,
    /// 0..=1.
    pub mood: f32,
    pub commute: String,
}

/// One choice of a setting.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingChoice {
    pub value: Value,
    pub label: String,
}

/// One game option.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SettingState {
    pub id: String,
    /// The options tab it sits on: `display`, `audio` or `game`.
    pub tab: String,
    pub label: String,
    /// `toggle` (a check box), `choice` (a selector) or `level` (0..=1, a bar with steppers).
    pub kind: String,
    pub value: Value,
    pub choices: Vec<SettingChoice>,
}

/// A city of the region, where its name tag stands on screen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionCity {
    pub id: String,
    pub name: String,
    pub population: i64,
    pub x: f32,
    pub y: f32,
}

/// The tile the player picked in the region, and the card shown for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionPick {
    /// The city's id, or empty for unclaimed land.
    pub city: String,
    pub name: String,
    pub sub: String,
    pub population: i64,
    /// Residential, commercial and industrial shares, in percent.
    pub mix: Vec<i32>,
    pub rating: i32,
    pub funds: i64,
    pub played: String,
    /// A sentence about unclaimed land.
    pub text: String,
    /// The point on screen the card's reticle marks.
    pub x: f32,
    pub y: f32,
}

/// A region the player can open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionEntry {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub current: bool,
}

/// The region view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionState {
    pub name: String,
    /// `9 cities on 17 tiles`.
    pub tiles: String,
    pub population: i64,
    pub growth: i64,
    pub residential: i64,
    pub commercial: i64,
    pub industrial: i64,
    pub show_names: bool,
    pub show_borders: bool,
    pub cities: Vec<RegionCity>,
    pub picked: Option<RegionPick>,
    pub regions: Vec<RegionEntry>,
    /// The region was saved a moment ago.
    pub saved: bool,
    /// The Giant City mod is running, so the region can be converted into one mega city.
    pub large_city_available: bool,
    /// The region already is one mega city: a theme shows a badge instead of the way to convert it.
    pub is_large_city: bool,
    /// The dialog that converts the region (after one backup) is open.
    pub large_confirm_open: bool,
    /// The backup and the conversion are running.
    pub giant_working: bool,
    /// Why the last conversion failed; empty when it did not.
    pub giant_error: String,
    /// The region has at least one backup to go back to (Avenue-only).
    pub has_backups: bool,
    /// The region's backups, newest first.
    pub backups: Vec<RegionBackupEntry>,
    /// The dialog that restores one of the backups is open.
    pub restore_open: bool,
    /// A backup is being put back.
    pub restore_working: bool,
    /// Why the last restore failed; empty when it did not.
    pub restore_error: String,
    /// The buttons the running mods placed on the region view, in the order they registered them.
    pub region_mod_buttons: Vec<RegionModButton>,
    /// The question a running mod asks the player, oldest first; a theme shows the first one.
    pub mod_confirm: Option<RegionModConfirm>,
    /// The progress of the running mods' region tasks, in the order they started.
    pub mod_progress: Vec<RegionModProgress>,
}

/// A button a running mod placed on the region view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionModButton {
    /// The mod's own id of the button.
    pub id: String,
    /// The mod that placed it.
    pub owner: String,
    pub label: String,
    /// A disabled button is shown greyed out.
    pub enabled: bool,
}

/// A yes-or-no question a running mod asks the player on the region view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionModConfirm {
    /// The mod's own id of the question.
    pub id: String,
    /// The mod that asks.
    pub owner: String,
    pub text: String,
}

/// The progress of a running mod's region task: `done` of `total` steps.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionModProgress {
    /// The mod's own id of the task.
    pub id: String,
    /// The mod whose task it is.
    pub owner: String,
    pub done: u32,
    pub total: u32,
}

/// One backup of the region the player can go back to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RegionBackupEntry {
    /// What `region.act('restoreBackupConfirm', id)` names.
    pub id: String,
    /// When it was made: `2026-12-05 08:00:00`.
    pub made: String,
    /// `16 tiles`.
    pub tiles: String,
}

/// A loaded mod and the settings it declares, for the options window's Mods tab.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModSettingsEntry {
    pub id: String,
    pub name: String,
    /// The mod's one-line description, already in the game's language (empty when it has none).
    pub summary: String,
    pub version: String,
    /// Who made the mod, as its manifest lists them (`"Ana, Bo"`); empty when it names nobody.
    pub author: String,
    /// What the mod is made of: `native` (code linked into Avenue), `wasm` (code run in a sandbox) or `content`
    /// (files only).
    pub kind: String,
    /// The mod's mark when it has no picture: the initials of its first two words (`TT` for Traffic Tint), or the
    /// first letter of a one-word name.
    pub monogram: String,
    /// `official` (ships with Avenue), `curated` (trusted by the player) or `local` (not trusted yet).
    pub badge: String,
    /// The mod is running this session.
    pub running: bool,
    pub controls: Vec<ModSettingControl>,
}

/// One setting of a mod.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModSettingControl {
    pub key: String,
    pub label: String,
    /// `bool` (a check box), `int` or `float` (a number between `min` and `max`, by `step`), `enum` (one of
    /// `choices`, by index) or `string` (a line of text).
    pub kind: String,
    pub value: Value,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub choices: Vec<SettingChoice>,
    /// Another mod holds the setting at its value; a theme shows it read-only.
    pub pinned: bool,
}

/// The warning that a mod which is on makes saves the original game may not read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompatState {
    /// The open dialog, if any.
    pub prompt: Option<CompatPrompt>,
    /// A message that does not stop the player, if any.
    pub notice: Option<CompatNotice>,
}

/// The dialog that offers to back a region up.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompatPrompt {
    /// `ask`, `working` (copying), `done` or `failed`.
    pub phase: String,
    pub region: String,
    /// The names of the mods that are on and break original saves.
    pub mods: Vec<String>,
    /// The region folder's size, such as `42.5 MB`.
    pub size: String,
    /// Where the backup was made, once `done`.
    pub destination: String,
    /// Why the backup failed, once `failed`.
    pub error: String,
    /// Whether the next answer becomes the setting.
    pub remember: bool,
    /// Whether a city is waiting to be entered once the dialog is answered.
    pub entering: bool,
}

/// A message about backups and compatibility.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompatNotice {
    /// `info` or `warn`.
    pub kind: String,
    pub title: String,
    pub text: String,
}

/// The snapshot's fields with their schema keys. Listing a field twice or leaving one out does not compile: the
/// destructuring below names every field.
macro_rules! snapshot_fields {
    ($callback:ident!($($args:tt)*)) => {
        $callback!(($($args)*)
    city => "city",
    funds => "funds",
    date => "date",
    speed => "speed",
    rci => "rci",
    camera => "camera",
    active_tool => "activeTool",
    query_target => "queryTarget",
    minimap => "minimap",
    polls => "polls",
    news => "news",
    mod_toolbar => "modToolbar",
    mod_panels => "modPanels",
    mod_controls => "modControls",
    toasts => "toasts",
    tutorial => "tutorial",
    modal => "modal",
    mods => "mods",
    scene => "scene",
    build_menu => "buildMenu",
    budget => "budget",
    advisors => "advisors",
    notes => "notes",
    demand => "demand",
    graphs => "graphs",
    data_views => "dataViews",
    neighbors => "neighbors",
    radio => "radio",
    mysims => "mysims",
    settings => "settings",
    region => "region",
    advisor_faces => "advisorFaces",
    hud_layout => "hudLayout",
    show_fps => "showFps",
    fps_text => "fpsText",
    compat => "compat",
    mod_settings => "modSettings"
        )
    };
}

/// Compares, copies and serializes the changed fields of a snapshot; see [`UiStateSnapshot::patch_into`].
macro_rules! patch_fields {
    (($new:ident, $last:ident, $patch:ident) $($field:ident => $key:literal),* $(,)?) => {{
        let UiStateSnapshot { $($field: _),* } = $new;
        $(
            if $new.$field != $last.$field {
                $last.$field.clone_from(&$new.$field);
                let value = serde_json::to_value(&$new.$field).unwrap_or(Value::Null);
                $patch.changed.insert($key.to_owned(), value);
            }
        )*
    }};
}

macro_rules! patched_fields {
    ($new:ident, $last:ident, $patch:ident) => {
        snapshot_fields!(patch_fields!($new, $last, $patch))
    };
}

/// The schema keys [`UiStateSnapshot::patch_into`] covers, in declaration order.
macro_rules! key_list {
    (() $($field:ident => $key:literal),* $(,)?) => {
        [$($key),*]
    };
}

/// Everything the UI shows of the game, as of one frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiStateSnapshot {
    pub city: CityState,
    pub funds: FundsState,
    pub date: DateState,
    /// 0 paused, 1 slow, 2 medium, 3 fast.
    pub speed: u8,
    pub rci: RciState,
    pub camera: CameraState,
    pub active_tool: Option<ToolState>,
    pub query_target: Option<QueryTarget>,
    pub minimap: MinimapState,
    pub polls: Vec<PollState>,
    pub news: Vec<NewsItem>,
    pub mod_toolbar: Vec<ModButton>,
    pub mod_panels: Vec<ModPanel>,
    /// The controls of each mod panel, by `<mod id>/<panel id>`: what a theme needs to draw the panel's buttons,
    /// toggles and sliders, which `mod_panels` leaves out.
    pub mod_controls: BTreeMap<String, ModControls>,
    pub toasts: Vec<Toast>,
    /// The tutorial's instruction window while a tutorial shows one.
    pub tutorial: Option<TutorialState>,
    pub modal: Option<ModalState>,
    /// Each running mod's public UI data, by mod id; a fragment sees its own entry as `mod`.
    pub mods: BTreeMap<String, Value>,
    /// The world under the HUD: `city` or `region`.
    pub scene: String,
    pub build_menu: Vec<BuildCategory>,
    pub budget: BudgetState,
    pub advisors: Vec<AdvisorState>,
    pub notes: Vec<NoteState>,
    pub demand: Vec<DemandGroup>,
    pub graphs: Vec<GraphState>,
    pub data_views: DataViewsState,
    pub neighbors: NeighborsState,
    pub radio: RadioState,
    pub mysims: Vec<MySimState>,
    pub settings: Vec<SettingState>,
    pub region: RegionState,
    /// Whether the game draws the advisors' heads into the `advisor-face:<role>` holes; without them a theme shows
    /// a stand-in instead of a hole.
    pub advisor_faces: bool,
    /// Where the build menus stand: `horizontal` (also when empty), a dock along the bottom edge, or `vertical`, a
    /// sidebar on the left.
    pub hud_layout: String,
    /// Whether the frame-rate badge is shown.
    pub show_fps: bool,
    /// The badge's line, such as `120 FPS · 8.3 ms`; empty while hidden or not yet measured.
    pub fps_text: String,
    /// The save-compatibility dialog and notice.
    pub compat: CompatState,
    /// The loaded mods with their settings, for the options window's Mods tab.
    pub mod_settings: Vec<ModSettingsEntry>,
}

impl UiStateSnapshot {
    /// The snapshot as the templates see it: an object with one key per field.
    #[must_use]
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| Value::Object(Map::new()))
    }

    /// Brings `last` up to this snapshot field by field and returns the top-level keys that changed, with their new
    /// value: the same patch as [`UiPatch::diff`] of the two JSON forms, but only the changed fields are cloned and
    /// serialized, so a frame where only the date ticks does not serialize the build menus again.
    pub fn patch_into(&self, last: &mut UiStateSnapshot) -> UiPatch {
        let mut patch = UiPatch::default();
        patched_fields!(self, last, patch);
        patch
    }

    /// The keys [`UiStateSnapshot::patch_into`] patches; the tests hold them equal to [`UiStateSnapshot::KEYS`].
    pub const PATCHED_KEYS: [&'static str; 37] = snapshot_fields!(key_list!());

    /// The top-level keys of the schema, in declaration order.
    pub const KEYS: [&'static str; 37] = [
        "city",
        "funds",
        "date",
        "speed",
        "rci",
        "camera",
        "activeTool",
        "queryTarget",
        "minimap",
        "polls",
        "news",
        "modToolbar",
        "modPanels",
        "modControls",
        "toasts",
        "tutorial",
        "modal",
        "mods",
        "scene",
        "buildMenu",
        "budget",
        "advisors",
        "notes",
        "demand",
        "graphs",
        "dataViews",
        "neighbors",
        "radio",
        "mysims",
        "settings",
        "region",
        "advisorFaces",
        "hudLayout",
        "showFps",
        "fpsText",
        "compat",
        "modSettings",
    ];
}

/// The shallow diff of two snapshots: the top-level keys whose value changed, with the new value.
///
/// Shallow on purpose: it is cheap to compute every frame, tells the host whether anything has to be rendered at
/// all, and lets it see what kind of change it was (the date ticking, a toast appearing).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiPatch {
    pub changed: BTreeMap<String, Value>,
}

impl UiPatch {
    /// The keys of `new` that differ from `old` (both the JSON form of a snapshot).
    #[must_use]
    pub fn diff(old: &Value, new: &Value) -> UiPatch {
        let mut patch = UiPatch::default();
        let empty = Map::new();
        let old = old.as_object().unwrap_or(&empty);
        for (key, value) in new.as_object().unwrap_or(&empty) {
            if old.get(key) != Some(value) {
                patch.changed.insert(key.clone(), value.clone());
            }
        }
        patch
    }

    /// Brings `state` up to date.
    pub fn apply(&self, state: &mut Value) {
        if !state.is_object() {
            *state = Value::Object(Map::new());
        }
        if let Some(map) = state.as_object_mut() {
            for (key, value) in &self.changed {
                map.insert(key.clone(), value.clone());
            }
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    /// Whether `key` changed.
    #[must_use]
    pub fn touches(&self, key: &str) -> bool {
        self.changed.contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The key names are the public schema themes are written against: camelCase, one per field, none missing.
    #[test]
    fn the_schema_keys_are_camel_case_and_complete() {
        let value = UiStateSnapshot::default().to_value();
        let keys: Vec<&str> = value.as_object().unwrap().keys().map(String::as_str).collect();
        let mut expected = UiStateSnapshot::KEYS.to_vec();
        expected.sort_unstable();
        let mut got = keys.clone();
        got.sort_unstable();
        assert_eq!(got, expected);
        assert_eq!(value["funds"]["monthlyNet"], json!(0));
        assert_eq!(value["activeTool"], Value::Null);
    }

    /// Behaviour: the region's mod slots (buttons, the question, the task progress) are in the schema under
    /// camelCase keys, empty by default, and read back as written.
    /// Why: port-only; a theme shows any mod's region buttons and dialogs from these keys, naming no mod.
    #[test]
    fn the_region_mod_slots_are_in_the_schema() {
        let empty = serde_json::to_value(RegionState::default()).unwrap();
        assert_eq!(empty["regionModButtons"], json!([]));
        assert_eq!(empty["modConfirm"], Value::Null);
        assert_eq!(empty["modProgress"], json!([]));
        let region = RegionState {
            region_mod_buttons: vec![RegionModButton {
                id: "convert".into(),
                owner: "a_mod".into(),
                label: "Convert".into(),
                enabled: true,
            }],
            mod_confirm: Some(RegionModConfirm { id: "sure".into(), owner: "a_mod".into(), text: "Sure?".into() }),
            mod_progress: vec![RegionModProgress { id: "job".into(), owner: "a_mod".into(), done: 3, total: 9 }],
            ..RegionState::default()
        };
        let value = serde_json::to_value(&region).unwrap();
        assert_eq!(
            value["regionModButtons"][0],
            json!({"id": "convert", "owner": "a_mod", "label": "Convert", "enabled": true})
        );
        assert_eq!(value["modConfirm"], json!({"id": "sure", "owner": "a_mod", "text": "Sure?"}));
        assert_eq!(value["modProgress"][0], json!({"id": "job", "owner": "a_mod", "done": 3, "total": 9}));
        assert_eq!(serde_json::from_value::<RegionState>(value).unwrap(), region);
    }

    /// A field-by-field patch gives the same keys and values as diffing the two JSON forms, and brings the kept
    /// snapshot up to date, so the host serializes only what moved (a ticking date leaves the build menus alone).
    #[test]
    fn the_field_patch_matches_the_json_diff() {
        let mut last = UiStateSnapshot::default();
        let mut next = UiStateSnapshot::default();
        assert!(next.patch_into(&mut last).is_empty(), "nothing moved");
        next.date.label = "Sep 2015".into();
        next.build_menu.push(BuildCategory::default());
        next.region.name = "Timbuktu".into();
        let expected = UiPatch::diff(&last.to_value(), &next.to_value());
        let patch = next.patch_into(&mut last);
        assert_eq!(patch, expected);
        assert_eq!(patch.changed.keys().collect::<Vec<_>>(), ["buildMenu", "date", "region"]);
        assert_eq!(last, next, "the kept snapshot is brought up to date");
        assert!(next.patch_into(&mut last).is_empty());
        let mut keys = UiStateSnapshot::PATCHED_KEYS.to_vec();
        let mut schema = UiStateSnapshot::KEYS.to_vec();
        keys.sort_unstable();
        schema.sort_unstable();
        assert_eq!(keys, schema, "every key of the schema is patched");
    }

    /// Most frames change nothing or only the date: the diff must say exactly which keys moved so the host can
    /// skip the render when the patch is empty.
    #[test]
    fn the_diff_names_only_the_changed_keys() {
        let mut a = UiStateSnapshot::default();
        a.city.name = "Porto Sereno".into();
        a.funds.balance = 184_220;
        let mut b = a.clone();
        assert!(UiPatch::diff(&a.to_value(), &b.to_value()).is_empty());
        b.funds.balance = 184_900;
        b.date.label = "Apr 2004".into();
        let patch = UiPatch::diff(&a.to_value(), &b.to_value());
        assert_eq!(patch.changed.keys().map(String::as_str).collect::<Vec<_>>(), ["date", "funds"]);
        assert!(patch.touches("funds") && !patch.touches("city"));
        assert_eq!(patch.changed["funds"]["balance"], json!(184_900));
    }

    /// A receiver that keeps the last state and applies each patch ends up with the sender's state.
    #[test]
    fn applying_the_diff_reproduces_the_new_state() {
        let a = UiStateSnapshot::default();
        let mut b = a.clone();
        b.speed = 3;
        b.toasts.push(Toast { id: "t1".into(), kind: "info".into(), text: "Saved".into() });
        b.active_tool = Some(ToolState { kind: "network".into(), id: "road".into(), name: "Road".into() });
        let mut state = a.to_value();
        UiPatch::diff(&state, &b.to_value()).apply(&mut state);
        assert_eq!(state, b.to_value());
        assert_eq!(serde_json::from_value::<UiStateSnapshot>(state).unwrap(), b);
    }

    /// A snapshot written by a newer game still reads: unknown keys are ignored, missing ones take their default.
    #[test]
    fn unknown_and_missing_keys_are_tolerated() {
        let snap: UiStateSnapshot =
            serde_json::from_value(json!({ "speed": 2, "futureKey": [1, 2], "city": { "name": "X" } })).unwrap();
        assert_eq!(snap.speed, 2);
        assert_eq!(snap.city.name, "X");
        assert_eq!(snap.city.population, 0);
    }
}
