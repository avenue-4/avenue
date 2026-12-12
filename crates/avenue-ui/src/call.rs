//! What the UI may ask of the game: a closed, typed set of calls.
//!
//! A template names a call by its public name (`call('sim.setSpeed', 2)`); the name and the arguments are checked
//! here, once, when the template is rendered. The host then runs the call through the same commands the classic
//! buttons use. Nothing a theme or a mod writes can reach the game except through this list.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The city's three modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CityMode {
    God,
    Mayor,
    MySim,
}

impl CityMode {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            CityMode::God => "god",
            CityMode::Mayor => "mayor",
            CityMode::MySim => "mysim",
        }
    }
}

/// A closed set of words a call takes as an argument: each variant has one public spelling.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$vdoc])* $variant),+
        }

        impl $name {
            /// Every word, in declaration order.
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The public spelling.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $($name::$variant => $word),+
                }
            }

            fn parse(word: &str, call: &str) -> Result<$name, CallError> {
                match word {
                    $($word => Ok($name::$variant),)+
                    other => Err(CallError(format!("{call}: unknown {} {other:?}", stringify!($name)))),
                }
            }
        }
    };
}

words!(
    /// `game.command(...)`: the commands of the options menu and the strip.
    GameCommand {
        Save = "save",
        Snapshot = "snapshot",
        /// Leaves for the region, saving the city first when it can be saved.
        ExitRegion = "exitRegion",
        ExitRegionWithoutSaving = "exitRegionWithoutSaving",
        /// Quits the game; over a city, saves it first when it can be saved.
        Quit = "quit",
        QuitWithoutSaving = "quitWithoutSaving",
        Undo = "undo",
        DayNight = "dayNight",
        RadioToggle = "radioToggle",
        RadioNext = "radioNext",
        MessageLog = "messageLog",
    }
);

words!(
    /// What a budget stepper changes: a tax rate or a department's funding.
    BudgetKind {
        Tax = "tax",
        Fund = "fund",
    }
);

words!(
    /// `budget.loan(...)`.
    LoanAction {
        Take = "take",
        Repay = "repay",
    }
);

words!(
    /// `advisor.act(...)`: what the player does with an advisor's message.
    AdvisorAction {
        Show = "show",
        Dismiss = "dismiss",
    }
);

words!(
    /// `neighbor.deal(...)`.
    DealAction {
        Propose = "propose",
        Review = "review",
        Cancel = "cancel",
    }
);

words!(
    /// `region.act(...)`: the region view's keys, its menu and the city card.
    RegionAction {
        Save = "save",
        Open = "open",
        New = "new",
        Rename = "rename",
        Delete = "delete",
        Pick = "pick",
        Unpick = "unpick",
        Play = "play",
        Found = "found",
        RenameCity = "renameCity",
        Abandon = "abandon",
        ToggleNames = "toggleNames",
        ToggleBorders = "toggleBorders",
        Options = "options",
        /// Opens the dialog that lists the region's backups.
        RestoreBackup = "restoreBackup",
        /// Puts the region back as the backup named by the call's id holds it.
        RestoreBackupConfirm = "restoreBackupConfirm",
        /// Closes the backups dialog without restoring.
        RestoreBackupCancel = "restoreBackupCancel",
        /// Presses a button a mod placed on the region view; the id is `<owner>/<button id>`.
        ModButton = "modButton",
        /// Answers yes to the question a mod asks; the id is `<owner>/<question id>`.
        ModConfirmYes = "modConfirmYes",
        /// Answers no to the question a mod asks; the id is `<owner>/<question id>`.
        ModConfirmNo = "modConfirmNo",
    }
);

words!(
    /// `compat.act(...)`: the player's answer to the save-compatibility dialog and its notice.
    CompatAction {
        /// Copy the region, then go on.
        Backup = "backup",
        /// Go on without a copy.
        Skip = "skip",
        /// Close the dialog and enter nothing.
        Cancel = "cancel",
        /// Tick or untick "remember my choice".
        Remember = "remember",
        /// Go on after the confirmation of a finished copy.
        Proceed = "proceed",
        /// Close the notice.
        Dismiss = "dismiss",
    }
);

words!(
    /// `mysim.act(...)`.
    MySimAction {
        MoveIn = "moveIn",
        Evict = "evict",
        Follow = "follow",
    }
);

/// One request of the UI to the game.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiCall {
    /// `sim.setSpeed(0..=3)`: 0 pauses.
    SimSetSpeed(u8),
    /// `city.setMode('god' | 'mayor' | 'mysim')`.
    CitySetMode(CityMode),
    /// `camera.zoom(+1 | -1)`: one level in (positive) or out.
    CameraZoom(i32),
    /// `camera.rotate(+1 | -1)`: a quarter turn clockwise (positive) or counter-clockwise.
    CameraRotate(i32),
    /// `tool.select({ kind, id })`.
    ToolSelect { kind: String, id: String },
    /// `tool.cancel()`.
    ToolCancel,
    /// `query.close()`.
    QueryClose,
    /// `mod.action(modId, action, payload?)`: handed to the mod `modId`.
    ModAction { mod_id: String, action: String, payload: Value },
    /// `ui.setTheme(id)`.
    UiSetTheme(String),
    /// `game.command('save' | 'quit' | ...)`.
    GameCommand(GameCommand),
    /// `budget.step('tax' | 'fund', id, delta)`: one stepper click on a tax rate or a department's funding.
    BudgetStep { kind: BudgetKind, id: String, delta: i32 },
    /// `budget.loan('take' | 'repay', id)`.
    BudgetLoan { action: LoanAction, id: String },
    /// `map.dataView(id)`: paints the city and the minimap with a data view; `'none'` turns it off.
    MapDataView(String),
    /// `advisor.act(id, 'show' | 'dismiss')`.
    AdvisorAct { id: String, action: AdvisorAction },
    /// `neighbor.deal(id, 'propose' | 'review' | 'cancel')`.
    NeighborDeal { id: String, action: DealAction },
    /// `modal.answer(index)`: the button of the open dialog the player chose.
    ModalAnswer(u8),
    /// `modal.check(on)`: the open dialog's check box, checked or not.
    ModalCheck(bool),
    /// `tutorial.answer(index)`: the button of the tutorial window the player chose.
    TutorialAnswer(u8),
    /// `region.act(action, id?)`.
    RegionAct { action: RegionAction, id: String },
    /// `compat.act(action)`.
    CompatAct(CompatAction),
    /// `mysim.act(action, id)`.
    MySimAct { action: MySimAction, id: String },
    /// `settings.set(id, value)`: a boolean, a number or a word.
    SettingsSet { id: String, value: Value },
    /// `mod.setSetting(modId, key, value)`: one setting of a mod's settings page, a boolean, a number or a word.
    ModSetSetting { mod_id: String, key: String, value: Value },
    /// `mod.resetSettings(modId)`: every setting of the mod back to the default its manifest declares (the Mods
    /// tab's Recommended button).
    ModResetSettings(String),
    /// `mod.disableSettings(modId)`: every on/off setting of the mod turned off (the Mods tab's Disable all button).
    ModDisableSettings(String),
}

/// Why a call was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallError(pub String);

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CallError {}

fn whole(args: &[Value], index: usize, name: &str, range: std::ops::RangeInclusive<i64>) -> Result<i64, CallError> {
    let n = args
        .get(index)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)))
        .ok_or_else(|| CallError(format!("{name}: argument {} must be a whole number", index + 1)))?;
    if !range.contains(&n) {
        return Err(CallError(format!("{name}: {n} is outside {}..={}", range.start(), range.end())));
    }
    Ok(n)
}

fn text(args: &[Value], index: usize, name: &str) -> Result<String, CallError> {
    match args.get(index) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err(CallError(format!("{name}: argument {} must be a non-empty string", index + 1))),
    }
}

/// A boolean, a number or a word: never a list, an object or nothing.
fn scalar(args: &[Value], index: usize, name: &str) -> Result<Value, CallError> {
    match args.get(index) {
        Some(value @ (Value::Bool(_) | Value::Number(_) | Value::String(_))) => Ok(value.clone()),
        _ => Err(CallError(format!("{name}: argument {} must be a boolean, a number or a word", index + 1))),
    }
}

fn at_most(args: &[Value], count: usize, name: &str) -> Result<(), CallError> {
    if args.len() > count {
        return Err(CallError(format!("{name}: takes {count} argument(s), got {}", args.len())));
    }
    Ok(())
}

impl UiCall {
    /// The names a template may call.
    pub const NAMES: [&'static str; 25] = [
        "sim.setSpeed",
        "city.setMode",
        "camera.zoom",
        "camera.rotate",
        "tool.select",
        "tool.cancel",
        "query.close",
        "mod.action",
        "ui.setTheme",
        "game.command",
        "budget.step",
        "budget.loan",
        "map.dataView",
        "advisor.act",
        "neighbor.deal",
        "modal.answer",
        "modal.check",
        "tutorial.answer",
        "region.act",
        "mysim.act",
        "settings.set",
        "compat.act",
        "mod.setSetting",
        "mod.resetSettings",
        "mod.disableSettings",
    ];

    /// Checks a call by name and arguments.
    pub fn parse(name: &str, args: &[Value]) -> Result<UiCall, CallError> {
        Ok(match name {
            "sim.setSpeed" => {
                at_most(args, 1, name)?;
                UiCall::SimSetSpeed(whole(args, 0, name, 0..=3)? as u8)
            }
            "city.setMode" => {
                at_most(args, 1, name)?;
                UiCall::CitySetMode(match text(args, 0, name)?.as_str() {
                    "god" => CityMode::God,
                    "mayor" => CityMode::Mayor,
                    "mysim" => CityMode::MySim,
                    other => return Err(CallError(format!("{name}: unknown mode {other:?}"))),
                })
            }
            "camera.zoom" => {
                at_most(args, 1, name)?;
                UiCall::CameraZoom(whole(args, 0, name, -5..=5)? as i32)
            }
            "camera.rotate" => {
                at_most(args, 1, name)?;
                UiCall::CameraRotate(whole(args, 0, name, -3..=3)? as i32)
            }
            "tool.select" => {
                at_most(args, 1, name)?;
                let Some(Value::Object(tool)) = args.first() else {
                    return Err(CallError(format!("{name}: needs {{ kind, id }}")));
                };
                let field = |key: &str| match tool.get(key) {
                    Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
                    Some(Value::Number(n)) => Ok(n.to_string()),
                    _ => Err(CallError(format!("{name}: needs a non-empty \"{key}\""))),
                };
                UiCall::ToolSelect { kind: field("kind")?, id: field("id")? }
            }
            "tool.cancel" => {
                at_most(args, 0, name)?;
                UiCall::ToolCancel
            }
            "query.close" => {
                at_most(args, 0, name)?;
                UiCall::QueryClose
            }
            "mod.action" => {
                at_most(args, 3, name)?;
                UiCall::ModAction {
                    mod_id: text(args, 0, name)?,
                    action: text(args, 1, name)?,
                    payload: args.get(2).cloned().unwrap_or(Value::Null),
                }
            }
            "ui.setTheme" => {
                at_most(args, 1, name)?;
                UiCall::UiSetTheme(text(args, 0, name)?)
            }
            "game.command" => {
                at_most(args, 1, name)?;
                UiCall::GameCommand(GameCommand::parse(&text(args, 0, name)?, name)?)
            }
            "budget.step" => {
                at_most(args, 3, name)?;
                UiCall::BudgetStep {
                    kind: BudgetKind::parse(&text(args, 0, name)?, name)?,
                    id: text(args, 1, name)?,
                    delta: whole(args, 2, name, -10..=10)? as i32,
                }
            }
            "budget.loan" => {
                at_most(args, 2, name)?;
                UiCall::BudgetLoan { action: LoanAction::parse(&text(args, 0, name)?, name)?, id: text(args, 1, name)? }
            }
            "map.dataView" => {
                at_most(args, 1, name)?;
                UiCall::MapDataView(text(args, 0, name)?)
            }
            "advisor.act" => {
                at_most(args, 2, name)?;
                UiCall::AdvisorAct {
                    id: text(args, 0, name)?,
                    action: AdvisorAction::parse(&text(args, 1, name)?, name)?,
                }
            }
            "neighbor.deal" => {
                at_most(args, 2, name)?;
                UiCall::NeighborDeal {
                    id: text(args, 0, name)?,
                    action: DealAction::parse(&text(args, 1, name)?, name)?,
                }
            }
            "modal.answer" => {
                at_most(args, 1, name)?;
                UiCall::ModalAnswer(whole(args, 0, name, 0..=3)? as u8)
            }
            "modal.check" => {
                at_most(args, 1, name)?;
                match args.first() {
                    Some(Value::Bool(on)) => UiCall::ModalCheck(*on),
                    _ => return Err(CallError(format!("{name}: argument 1 must be a boolean"))),
                }
            }
            "tutorial.answer" => {
                at_most(args, 1, name)?;
                UiCall::TutorialAnswer(whole(args, 0, name, 0..=3)? as u8)
            }
            "region.act" => {
                at_most(args, 2, name)?;
                let id = if args.len() > 1 { text(args, 1, name)? } else { String::new() };
                UiCall::RegionAct { action: RegionAction::parse(&text(args, 0, name)?, name)?, id }
            }
            "compat.act" => {
                at_most(args, 1, name)?;
                UiCall::CompatAct(CompatAction::parse(&text(args, 0, name)?, name)?)
            }
            "mysim.act" => {
                at_most(args, 2, name)?;
                UiCall::MySimAct { action: MySimAction::parse(&text(args, 0, name)?, name)?, id: text(args, 1, name)? }
            }
            "settings.set" => {
                at_most(args, 2, name)?;
                let value = scalar(args, 1, name)?;
                UiCall::SettingsSet { id: text(args, 0, name)?, value }
            }
            "mod.setSetting" => {
                at_most(args, 3, name)?;
                UiCall::ModSetSetting {
                    mod_id: text(args, 0, name)?,
                    key: text(args, 1, name)?,
                    value: scalar(args, 2, name)?,
                }
            }
            "mod.resetSettings" => {
                at_most(args, 1, name)?;
                UiCall::ModResetSettings(text(args, 0, name)?)
            }
            "mod.disableSettings" => {
                at_most(args, 1, name)?;
                UiCall::ModDisableSettings(text(args, 0, name)?)
            }
            other => return Err(CallError(format!("unknown call {other:?}"))),
        })
    }

    /// The arguments [`UiCall::parse`] takes to make this call.
    fn args(&self) -> Vec<Value> {
        match self {
            UiCall::SimSetSpeed(n) | UiCall::ModalAnswer(n) | UiCall::TutorialAnswer(n) => vec![json!(n)],
            UiCall::CitySetMode(mode) => vec![json!(mode.name())],
            UiCall::CameraZoom(n) | UiCall::CameraRotate(n) => vec![json!(n)],
            UiCall::ToolSelect { kind, id } => vec![json!({ "kind": kind, "id": id })],
            UiCall::ToolCancel | UiCall::QueryClose => Vec::new(),
            UiCall::ModAction { mod_id, action, payload } => vec![json!(mod_id), json!(action), payload.clone()],
            UiCall::UiSetTheme(id)
            | UiCall::MapDataView(id)
            | UiCall::ModResetSettings(id)
            | UiCall::ModDisableSettings(id) => vec![json!(id)],
            UiCall::GameCommand(command) => vec![json!(command.name())],
            UiCall::BudgetStep { kind, id, delta } => vec![json!(kind.name()), json!(id), json!(delta)],
            UiCall::BudgetLoan { action, id } => vec![json!(action.name()), json!(id)],
            UiCall::AdvisorAct { id, action } => vec![json!(id), json!(action.name())],
            UiCall::NeighborDeal { id, action } => vec![json!(id), json!(action.name())],
            UiCall::ModalCheck(on) => vec![json!(on)],
            UiCall::RegionAct { action, id } if id.is_empty() => vec![json!(action.name())],
            UiCall::RegionAct { action, id } => vec![json!(action.name()), json!(id)],
            UiCall::MySimAct { action, id } => vec![json!(action.name()), json!(id)],
            UiCall::CompatAct(action) => vec![json!(action.name())],
            UiCall::SettingsSet { id, value } => vec![json!(id), value.clone()],
            UiCall::ModSetSetting { mod_id, key, value } => vec![json!(mod_id), json!(key), value.clone()],
        }
    }

    /// The call's public name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            UiCall::SimSetSpeed(_) => "sim.setSpeed",
            UiCall::CitySetMode(_) => "city.setMode",
            UiCall::CameraZoom(_) => "camera.zoom",
            UiCall::CameraRotate(_) => "camera.rotate",
            UiCall::ToolSelect { .. } => "tool.select",
            UiCall::ToolCancel => "tool.cancel",
            UiCall::QueryClose => "query.close",
            UiCall::ModAction { .. } => "mod.action",
            UiCall::UiSetTheme(_) => "ui.setTheme",
            UiCall::GameCommand(_) => "game.command",
            UiCall::BudgetStep { .. } => "budget.step",
            UiCall::BudgetLoan { .. } => "budget.loan",
            UiCall::MapDataView(_) => "map.dataView",
            UiCall::AdvisorAct { .. } => "advisor.act",
            UiCall::NeighborDeal { .. } => "neighbor.deal",
            UiCall::ModalAnswer(_) => "modal.answer",
            UiCall::ModalCheck(_) => "modal.check",
            UiCall::TutorialAnswer(_) => "tutorial.answer",
            UiCall::RegionAct { .. } => "region.act",
            UiCall::MySimAct { .. } => "mysim.act",
            UiCall::CompatAct(_) => "compat.act",
            UiCall::SettingsSet { .. } => "settings.set",
            UiCall::ModSetSetting { .. } => "mod.setSetting",
            UiCall::ModResetSettings(_) => "mod.resetSettings",
            UiCall::ModDisableSettings(_) => "mod.disableSettings",
        }
    }
}

/// What an event attribute does: a call to the game, or a change of the UI's own local state (`local.*` in
/// expressions: which panel is open, which tab is shown).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiAction {
    Call(UiCall),
    /// `set('key', value)`.
    SetLocal {
        key: String,
        value: Value,
    },
    /// `toggle('key')`.
    ToggleLocal {
        key: String,
    },
    /// `set('a', 1, 'b', 2)`: several keys at once, so one click can change a tab and clear a search together.
    SetLocals(Vec<(String, Value)>),
    /// `a; b`: several actions from one event, run in order.
    Sequence(Vec<UiAction>),
}

impl UiAction {
    /// Checks the function an event attribute calls: `call(name, args...)`, `set(key, value)`, `toggle(key)`.
    pub fn parse(function: &str, args: &[Value]) -> Result<UiAction, CallError> {
        match function {
            "call" => {
                let name = text(args, 0, "call")?;
                UiCall::parse(&name, &args[1..]).map(UiAction::Call)
            }
            "set" if args.len() > 2 => {
                if args.len() % 2 != 0 {
                    return Err(CallError("set takes pairs of a key and a value".into()));
                }
                let pairs =
                    args.chunks(2).map(|pair| Ok((text(pair, 0, "set")?, pair[1].clone()))).collect::<Result<_, _>>();
                pairs.map(UiAction::SetLocals)
            }
            "set" => {
                at_most(args, 2, "set")?;
                Ok(UiAction::SetLocal {
                    key: text(args, 0, "set")?,
                    value: args.get(1).cloned().unwrap_or(Value::Null),
                })
            }
            "toggle" => {
                at_most(args, 1, "toggle")?;
                Ok(UiAction::ToggleLocal { key: text(args, 0, "toggle")? })
            }
            other => Err(CallError(format!("unknown function {other:?}: use call(...), set(...) or toggle(...)"))),
        }
    }

    /// The single actions this one stands for: a sequence is spread out, anything else is itself.
    #[must_use]
    pub fn flatten(self) -> Vec<UiAction> {
        match self {
            UiAction::Sequence(steps) => steps.into_iter().flat_map(UiAction::flatten).collect(),
            single => vec![single],
        }
    }

    /// The action as the text of a `data-av-on-*` attribute.
    #[must_use]
    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Reads a `data-av-on-*` attribute back. The attribute is not trusted: every step must pass the same checks
    /// as an action written in a template ([`UiCall::parse`]), else nothing is run.
    #[must_use]
    pub fn decode(text: &str) -> Option<UiAction> {
        serde_json::from_str(text).ok().filter(UiAction::is_valid)
    }

    fn is_valid(&self) -> bool {
        match self {
            UiAction::Call(call) => UiCall::parse(call.name(), &call.args()).as_ref() == Ok(call),
            UiAction::SetLocal { key, .. } | UiAction::ToggleLocal { key } => !key.is_empty(),
            UiAction::SetLocals(pairs) => pairs.iter().all(|(key, _)| !key.is_empty()),
            UiAction::Sequence(steps) => steps.iter().all(UiAction::is_valid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `set` with pairs changes several keys at once.
    #[test]
    fn set_takes_pairs() {
        let action = UiAction::parse("set", &[json!("a"), json!(1), json!("b"), json!("")]).unwrap();
        assert_eq!(action, UiAction::SetLocals(vec![("a".into(), json!(1)), ("b".into(), json!(""))]));
        assert!(UiAction::parse("set", &[json!("a"), json!(1), json!("b")]).is_err());
    }

    /// Every public name parses to its own variant and reports that name back: the list in the docs, the parser
    /// and the enum cannot drift apart.
    #[test]
    fn every_public_name_parses() {
        let samples: [(&str, Vec<Value>); 25] = [
            ("sim.setSpeed", vec![json!(2)]),
            ("city.setMode", vec![json!("mayor")]),
            ("camera.zoom", vec![json!(-1)]),
            ("camera.rotate", vec![json!(1)]),
            ("tool.select", vec![json!({ "kind": "zone", "id": "res-low" })]),
            ("tool.cancel", vec![]),
            ("query.close", vec![]),
            ("mod.action", vec![json!("road_zone_qol"), json!("snap"), json!({ "on": true })]),
            ("ui.setTheme", vec![json!("noite")]),
            ("game.command", vec![json!("save")]),
            ("budget.step", vec![json!("tax"), json!("res-1"), json!(-1)]),
            ("budget.loan", vec![json!("take"), json!("loan-25000")]),
            ("map.dataView", vec![json!("zones")]),
            ("advisor.act", vec![json!("safety"), json!("show")]),
            ("neighbor.deal", vec![json!("oak-valley"), json!("propose")]),
            ("modal.answer", vec![json!(1)]),
            ("modal.check", vec![json!(true)]),
            ("tutorial.answer", vec![json!(0)]),
            ("region.act", vec![json!("pick"), json!("big-city")]),
            ("mysim.act", vec![json!("follow"), json!("sim-1")]),
            ("settings.set", vec![json!("shadows"), json!(true)]),
            ("compat.act", vec![json!("backup")]),
            ("mod.setSetting", vec![json!("sample_a"), json!("interval"), json!(10)]),
            ("mod.resetSettings", vec![json!("sample_a")]),
            ("mod.disableSettings", vec![json!("sample_a")]),
        ];
        assert_eq!(samples.len(), UiCall::NAMES.len());
        for (name, args) in samples {
            let call = UiCall::parse(name, &args).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(call.name(), name);
            assert!(UiCall::NAMES.contains(&name));
        }
        assert_eq!(UiCall::parse("sim.setSpeed", &[json!(0)]), Ok(UiCall::SimSetSpeed(0)));
        assert_eq!(UiCall::parse("city.setMode", &[json!("god")]), Ok(UiCall::CitySetMode(CityMode::God)));
        assert_eq!(
            UiCall::parse("region.act", &[json!("unpick")]),
            Ok(UiCall::RegionAct { action: RegionAction::Unpick, id: String::new() })
        );
        for command in GameCommand::ALL {
            assert_eq!(UiCall::parse("game.command", &[json!(command.name())]), Ok(UiCall::GameCommand(*command)));
        }
    }

    /// A theme is untrusted text: a call outside the list, a speed the game does not have or a missing argument
    /// must be refused before anything reaches the simulator.
    #[test]
    fn bad_calls_are_refused() {
        assert!(UiCall::parse("sim.setSpeed", &[json!(7)]).is_err());
        assert!(UiCall::parse("sim.setSpeed", &[json!("fast")]).is_err());
        assert!(UiCall::parse("sim.setSpeed", &[json!(1.5)]).is_err());
        assert!(UiCall::parse("sim.setSpeed", &[]).is_err());
        assert!(UiCall::parse("sim.setSpeed", &[json!(1), json!(2)]).is_err());
        assert!(UiCall::parse("city.setMode", &[json!("admin")]).is_err());
        assert!(UiCall::parse("tool.select", &[json!({ "kind": "zone" })]).is_err());
        assert!(UiCall::parse("sim.deleteCity", &[]).is_err());
        assert!(UiCall::parse("mod.action", &[json!("")]).is_err());
        assert!(UiAction::parse("eval", &[json!("1")]).is_err());
        assert!(UiCall::parse("game.command", &[json!("format-disk")]).is_err());
        assert!(UiCall::parse("budget.step", &[json!("tax"), json!("res"), json!(50)]).is_err());
        assert!(UiCall::parse("modal.check", &[json!("yes")]).is_err());
        assert!(UiCall::parse("modal.answer", &[json!(9)]).is_err());
        assert!(UiCall::parse("settings.set", &[json!("x"), json!({ "nested": 1 })]).is_err());
        assert!(UiCall::parse("region.act", &[json!("bulldozeRegion")]).is_err());
        assert!(UiCall::parse("compat.act", &[json!("deleteBackups")]).is_err());
    }

    /// A forged attribute cannot carry what a template could not: the decoded call is range-checked again, and one
    /// bad step voids the whole sequence.
    #[test]
    fn a_forged_attribute_is_refused() {
        for forged in [
            UiAction::Call(UiCall::SimSetSpeed(200)),
            UiAction::Call(UiCall::CameraZoom(1_000_000)),
            UiAction::Call(UiCall::ModalAnswer(9)),
            UiAction::Call(UiCall::BudgetStep { kind: BudgetKind::Tax, id: "r".into(), delta: i32::MAX }),
            UiAction::Call(UiCall::ModAction { mod_id: String::new(), action: "a".into(), payload: Value::Null }),
            UiAction::Call(UiCall::SettingsSet { id: "x".into(), value: json!({ "nested": 1 }) }),
            UiAction::ToggleLocal { key: String::new() },
            UiAction::Sequence(vec![UiAction::Call(UiCall::ToolCancel), UiAction::Call(UiCall::SimSetSpeed(4))]),
        ] {
            assert_eq!(UiAction::decode(&forged.encode()), None, "{forged:?}");
        }
        let region = UiAction::Call(UiCall::RegionAct { action: RegionAction::Save, id: String::new() });
        assert_eq!(UiAction::decode(&region.encode()), Some(region));
    }

    /// An action travels as an attribute of the rendered element and comes back when the element is clicked.
    #[test]
    fn an_action_survives_its_attribute() {
        for action in [
            UiAction::parse("call", &[json!("sim.setSpeed"), json!(3)]).unwrap(),
            UiAction::parse("call", &[json!("tool.select"), json!({ "kind": "network", "id": "road" })]).unwrap(),
            UiAction::parse("set", &[json!("panel"), json!("budget")]).unwrap(),
            UiAction::parse("toggle", &[json!("pollsOpen")]).unwrap(),
        ] {
            assert_eq!(UiAction::decode(&action.encode()), Some(action));
        }
        assert_eq!(UiAction::decode("{\"Call\":{\"SimSetSpeed\":9000}}"), None);
        assert_eq!(UiAction::decode("not json"), None);
    }

    /// Every call the list allows, one of each shape (with and without an optional id).
    fn one_of_each_call() -> Vec<UiCall> {
        vec![
            UiCall::SimSetSpeed(3),
            UiCall::CitySetMode(CityMode::MySim),
            UiCall::CameraZoom(-5),
            UiCall::CameraRotate(3),
            UiCall::ToolSelect { kind: "zone".into(), id: "res-low".into() },
            UiCall::ToolCancel,
            UiCall::QueryClose,
            UiCall::ModAction { mod_id: "m".into(), action: "go".into(), payload: json!({ "n": [1, 2] }) },
            UiCall::ModAction { mod_id: "m".into(), action: "go".into(), payload: Value::Null },
            UiCall::UiSetTheme("default".into()),
            UiCall::GameCommand(GameCommand::QuitWithoutSaving),
            UiCall::BudgetStep { kind: BudgetKind::Fund, id: "police".into(), delta: 10 },
            UiCall::BudgetLoan { action: LoanAction::Repay, id: "loan-1".into() },
            UiCall::MapDataView("none".into()),
            UiCall::AdvisorAct { id: "safety".into(), action: AdvisorAction::Dismiss },
            UiCall::NeighborDeal { id: "oak".into(), action: DealAction::Cancel },
            UiCall::ModalAnswer(3),
            UiCall::ModalCheck(false),
            UiCall::TutorialAnswer(0),
            UiCall::RegionAct { action: RegionAction::Save, id: String::new() },
            UiCall::RegionAct { action: RegionAction::RenameCity, id: "big-city".into() },
            UiCall::CompatAct(CompatAction::Remember),
            UiCall::MySimAct { action: MySimAction::Evict, id: "sim-2".into() },
            UiCall::SettingsSet { id: "volume".into(), value: json!(0.5) },
            UiCall::SettingsSet { id: "lang".into(), value: json!("pt") },
            UiCall::ModSetSetting { mod_id: "sample_a".into(), key: "enabled".into(), value: json!(false) },
            UiCall::ModSetSetting { mod_id: "sample_e".into(), key: "mode".into(), value: json!("fast") },
        ]
    }

    /// Every call shape crosses the rendered attribute and comes back as itself: the arguments a call is rebuilt
    /// from for the check are exactly the ones the template would have written.
    #[test]
    fn every_call_shape_survives_its_attribute() {
        for call in one_of_each_call() {
            let action = UiAction::Call(call.clone());
            assert_eq!(UiAction::decode(&action.encode()), Some(action), "{call:?}");
            assert!(UiCall::NAMES.contains(&call.name()), "{call:?}");
        }
    }

    /// The modes carry the same public names the template uses to ask for them.
    #[test]
    fn city_modes_have_their_public_names() {
        for (mode, name) in [(CityMode::God, "god"), (CityMode::Mayor, "mayor"), (CityMode::MySim, "mysim")] {
            assert_eq!(mode.name(), name);
            assert_eq!(UiCall::parse("city.setMode", &[json!(name)]), Ok(UiCall::CitySetMode(mode)));
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(name), "serde spells it the same way");
        }
    }

    /// Every word of every closed set parses back to itself, and a word of another set is refused with the set
    /// named in the message.
    #[test]
    fn every_word_parses_back_to_itself() {
        fn check<W: Copy + PartialEq + fmt::Debug>(all: &[W], name: fn(W) -> &'static str, call: &str, at: usize) {
            for word in all {
                let mut args = vec![json!("id"), json!("id")];
                args[at] = json!(name(*word));
                let parsed = UiCall::parse(call, &args).unwrap_or_else(|e| panic!("{call} {word:?}: {e}"));
                assert_eq!(parsed.args()[at], json!(name(*word)), "{call} {word:?}");
            }
        }
        check(LoanAction::ALL, LoanAction::name, "budget.loan", 0);
        check(AdvisorAction::ALL, AdvisorAction::name, "advisor.act", 1);
        check(DealAction::ALL, DealAction::name, "neighbor.deal", 1);
        check(RegionAction::ALL, RegionAction::name, "region.act", 0);
        check(MySimAction::ALL, MySimAction::name, "mysim.act", 0);
        assert_eq!(GameCommand::ALL.len(), 11);
        assert_eq!(RegionAction::ALL.len(), 20);
        for action in CompatAction::ALL {
            assert_eq!(UiCall::parse("compat.act", &[json!(action.name())]), Ok(UiCall::CompatAct(*action)));
        }
        for kind in BudgetKind::ALL {
            let call = UiCall::parse("budget.step", &[json!(kind.name()), json!("x"), json!(1)]).unwrap();
            assert_eq!(call, UiCall::BudgetStep { kind: *kind, id: "x".into(), delta: 1 });
        }
        let refused = UiCall::parse("budget.loan", &[json!("propose"), json!("x")]).unwrap_err();
        assert_eq!(refused.to_string(), "budget.loan: unknown LoanAction \"propose\"");
    }

    /// The mods' region actions name their target as `<owner>/<id>`: a button press and both answers to a question
    /// parse from the template's words and print back as the same arguments.
    #[test]
    fn mod_region_actions_parse_and_print() {
        for (word, action) in [
            ("modButton", RegionAction::ModButton),
            ("modConfirmYes", RegionAction::ModConfirmYes),
            ("modConfirmNo", RegionAction::ModConfirmNo),
        ] {
            let call = UiCall::parse("region.act", &[json!(word), json!("giant_city/mega")]);
            assert_eq!(call, Ok(UiCall::RegionAct { action, id: "giant_city/mega".into() }), "{word}");
            let call = call.unwrap();
            assert_eq!(call.args(), [json!(word), json!("giant_city/mega")], "{word}");
            let attribute = UiAction::Call(call.clone());
            assert_eq!(UiAction::decode(&attribute.encode()), Some(attribute), "{word}");
        }
    }

    /// The engine has no region action of its own for one mod: the words of the removed mega city dialog are
    /// unknown, and a mod's region button (the way such a mod reaches the player) still parses.
    #[test]
    fn region_act_refuses_the_removed_mega_city_words() {
        for word in ["megaCity", "megaCityConfirm", "megaCityCancel"] {
            let refused = UiCall::parse("region.act", &[json!(word)]).unwrap_err();
            assert_eq!(refused.to_string(), format!("region.act: unknown RegionAction \"{word}\""));
        }
        assert_eq!(
            UiCall::parse("region.act", &[json!("modButton"), json!("giant_city/mega")]),
            Ok(UiCall::RegionAct { action: RegionAction::ModButton, id: "giant_city/mega".into() })
        );
    }

    /// A number written where a name goes (`map.dataView(3)`, a numeric tool id) is the name's text.
    #[test]
    fn a_number_stands_for_a_name() {
        assert_eq!(UiCall::parse("map.dataView", &[json!(3)]), Ok(UiCall::MapDataView("3".into())));
        assert_eq!(
            UiCall::parse("tool.select", &[json!({ "kind": "network", "id": 42 })]),
            Ok(UiCall::ToolSelect { kind: "network".into(), id: "42".into() })
        );
        assert_eq!(
            UiCall::parse("region.act", &[json!("pick"), json!(7)]),
            Ok(UiCall::RegionAct { action: RegionAction::Pick, id: "7".into() })
        );
        assert!(UiCall::parse("map.dataView", &[json!(true)]).is_err(), "a boolean is not a name");
        assert!(UiCall::parse("map.dataView", &[json!(null)]).is_err());
    }

    /// `tool.select` takes one object with a non-empty `kind` and `id`; anything else is refused with a message
    /// that says what it needs.
    #[test]
    fn tool_select_needs_an_object_with_kind_and_id() {
        for args in [vec![], vec![json!("zone")], vec![json!(["zone", "res"])]] {
            let refused = UiCall::parse("tool.select", &args).unwrap_err();
            assert_eq!(refused.0, "tool.select: needs { kind, id }", "{args:?}");
        }
        let refused = UiCall::parse("tool.select", &[json!({ "kind": "", "id": "x" })]).unwrap_err();
        assert_eq!(refused.0, "tool.select: needs a non-empty \"kind\"");
        let refused = UiCall::parse("tool.select", &[json!({ "kind": "zone", "id": true })]).unwrap_err();
        assert_eq!(refused.0, "tool.select: needs a non-empty \"id\"");
    }

    /// A whole number may be written as `2.0`, and the ranges hold at both ends.
    #[test]
    fn whole_numbers_and_their_ranges() {
        assert_eq!(UiCall::parse("sim.setSpeed", &[json!(2.0)]), Ok(UiCall::SimSetSpeed(2)));
        assert_eq!(UiCall::parse("camera.zoom", &[json!(-5)]), Ok(UiCall::CameraZoom(-5)));
        assert_eq!(UiCall::parse("camera.zoom", &[json!(5)]), Ok(UiCall::CameraZoom(5)));
        assert_eq!(UiCall::parse("camera.rotate", &[json!(-3)]), Ok(UiCall::CameraRotate(-3)));
        assert_eq!(UiCall::parse("camera.zoom", &[json!(6)]).unwrap_err().0, "camera.zoom: 6 is outside -5..=5");
        assert!(UiCall::parse("camera.rotate", &[json!(4)]).is_err());
        assert!(UiCall::parse("sim.setSpeed", &[json!(-1)]).is_err());
        assert!(UiCall::parse("sim.setSpeed", &[json!(u64::MAX)]).is_err(), "too big for any range");
        assert!(UiCall::parse("sim.setSpeed", &[json!(1e300)]).is_err());
        assert!(UiCall::parse("budget.step", &[json!("tax"), json!("r"), json!(-10)]).is_ok());
        assert!(UiCall::parse("budget.step", &[json!("tax"), json!("r"), json!(-11)]).is_err());
        assert!(UiCall::parse("tutorial.answer", &[json!(4)]).is_err());
        let refused = UiCall::parse("modal.answer", &[json!("1")]).unwrap_err();
        assert_eq!(refused.to_string(), "modal.answer: argument 1 must be a whole number");
    }

    /// A call given more arguments than it takes is refused, so a typo cannot pass silently.
    #[test]
    fn extra_arguments_are_refused() {
        let extra = json!("extra");
        for (name, mut args) in [
            ("tool.cancel", vec![]),
            ("query.close", vec![]),
            ("ui.setTheme", vec![json!("a")]),
            ("compat.act", vec![json!("skip")]),
            ("mysim.act", vec![json!("follow"), json!("s")]),
            ("mod.action", vec![json!("m"), json!("a"), json!(null)]),
            ("settings.set", vec![json!("a"), json!(1)]),
            ("mod.setSetting", vec![json!("m"), json!("k"), json!(1)]),
            ("mod.resetSettings", vec![json!("m")]),
            ("mod.disableSettings", vec![json!("m")]),
        ] {
            assert!(UiCall::parse(name, &args).is_ok(), "{name}");
            args.push(extra.clone());
            let refused = UiCall::parse(name, &args).unwrap_err();
            assert!(refused.0.starts_with(&format!("{name}: takes ")), "{refused}");
        }
    }

    /// A setting takes a boolean, a number or a word, never a list, an object or nothing.
    #[test]
    fn a_setting_takes_a_scalar_value() {
        for value in [json!(true), json!(3), json!(0.25), json!("high")] {
            let call = UiCall::parse("settings.set", &[json!("s"), value.clone()]).unwrap();
            assert_eq!(call, UiCall::SettingsSet { id: "s".into(), value });
        }
        for value in [json!(null), json!([1]), json!({})] {
            assert!(UiCall::parse("settings.set", &[json!("s"), value.clone()]).is_err(), "{value}");
        }
        assert!(UiCall::parse("settings.set", &[json!("s")]).is_err());
        assert!(UiCall::parse("settings.set", &[json!(""), json!(1)]).is_err(), "the id is needed");
    }

    /// A mod setting names its mod and key and takes the same scalar values as a game option.
    #[test]
    fn a_mod_setting_names_its_mod_and_key() {
        for value in [json!(true), json!(7), json!(0.5), json!("night")] {
            let call = UiCall::parse("mod.setSetting", &[json!("m"), json!("k"), value.clone()]).unwrap();
            assert_eq!(call, UiCall::ModSetSetting { mod_id: "m".into(), key: "k".into(), value });
        }
        for value in [json!(null), json!([1]), json!({})] {
            assert!(UiCall::parse("mod.setSetting", &[json!("m"), json!("k"), value.clone()]).is_err(), "{value}");
        }
        assert!(UiCall::parse("mod.setSetting", &[json!("m"), json!("k")]).is_err(), "the value is needed");
        assert!(UiCall::parse("mod.setSetting", &[json!(""), json!("k"), json!(1)]).is_err(), "the mod is needed");
        assert!(UiCall::parse("mod.setSetting", &[json!("m"), json!(""), json!(1)]).is_err(), "the key is needed");
    }

    /// The Mods tab's two buttons name the mod they act on: Recommended puts every setting back to its default,
    /// Disable all turns every on/off setting off. A call without a mod is refused.
    #[test]
    fn the_mod_presets_name_their_mod() {
        assert_eq!(
            UiCall::parse("mod.resetSettings", &[json!("sample_a")]),
            Ok(UiCall::ModResetSettings("sample_a".into()))
        );
        assert_eq!(
            UiCall::parse("mod.disableSettings", &[json!("sample_a")]),
            Ok(UiCall::ModDisableSettings("sample_a".into()))
        );
        for name in ["mod.resetSettings", "mod.disableSettings"] {
            assert!(UiCall::parse(name, &[]).is_err(), "{name}: the mod is needed");
            assert!(UiCall::parse(name, &[json!("")]).is_err(), "{name}: the mod is needed");
        }
    }

    /// `set('key')` clears the key; `set()`, `toggle()` with extra arguments and `call()` with no name are refused,
    /// and so is an unknown call named through `call`.
    #[test]
    fn local_actions_check_their_arguments() {
        assert_eq!(
            UiAction::parse("set", &[json!("panel")]),
            Ok(UiAction::SetLocal { key: "panel".into(), value: Value::Null })
        );
        assert!(UiAction::parse("set", &[]).is_err());
        assert!(UiAction::parse("set", &[json!(""), json!(1)]).is_err());
        assert!(UiAction::parse("set", &[json!("a"), json!(1), json!(""), json!(2)]).is_err(), "an empty key");
        assert!(UiAction::parse("toggle", &[json!("a"), json!("b")]).is_err());
        assert!(UiAction::parse("toggle", &[]).is_err());
        assert!(UiAction::parse("call", &[]).is_err());
        assert_eq!(UiAction::parse("call", &[json!("sim.nuke")]).unwrap_err().0, "unknown call \"sim.nuke\"");
        assert_eq!(
            UiAction::parse("call", &[json!("tool.cancel")]),
            Ok(UiAction::Call(UiCall::ToolCancel)),
            "a call without arguments"
        );
        let refused = UiAction::parse("eval", &[]).unwrap_err();
        assert!(refused.to_string().contains("use call(...), set(...) or toggle(...)"), "{refused}");
        let as_error: &dyn std::error::Error = &refused;
        assert_eq!(as_error.to_string(), refused.0);
    }

    /// A sequence is spread into its single actions, nested sequences included, in order; a single action is
    /// itself.
    #[test]
    fn flatten_spreads_nested_sequences_in_order() {
        let a = UiAction::ToggleLocal { key: "a".into() };
        let b = UiAction::Call(UiCall::ToolCancel);
        let c = UiAction::SetLocal { key: "c".into(), value: json!(1) };
        let nested = UiAction::Sequence(vec![
            a.clone(),
            UiAction::Sequence(vec![b.clone(), UiAction::Sequence(vec![])]),
            c.clone(),
        ]);
        assert_eq!(nested.flatten(), [a.clone(), b, c]);
        assert_eq!(a.clone().flatten(), [a]);
        assert!(UiAction::Sequence(vec![]).flatten().is_empty());
    }

    /// A forged attribute that sets several keys at once is refused when one key is empty.
    #[test]
    fn a_forged_set_with_an_empty_key_is_refused() {
        let good = UiAction::SetLocals(vec![("a".into(), json!(1)), ("b".into(), json!(null))]);
        assert_eq!(UiAction::decode(&good.encode()), Some(good));
        let forged = UiAction::SetLocals(vec![("a".into(), json!(1)), (String::new(), json!(2))]);
        assert_eq!(UiAction::decode(&forged.encode()), None);
        assert_eq!(UiAction::decode(&UiAction::SetLocal { key: String::new(), value: json!(1) }.encode()), None);
        let forged_tool = UiAction::Call(UiCall::ToolSelect { kind: String::new(), id: "x".into() });
        assert_eq!(UiAction::decode(&forged_tool.encode()), None);
        let forged_view = UiAction::Call(UiCall::MapDataView(String::new()));
        assert_eq!(UiAction::decode(&forged_view.encode()), None);
    }
}
