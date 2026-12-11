//! A host for testing a mod on the machine, with no game: `cargo test` in the mod's own crate.
//!
//! A mod is a [`Hooks`] value; the game lends it a host on every call. [`TestHost`] is that host: it records every
//! command the mod queues and every line it logs, answers the reads from values the test seeded, and applies the
//! commands that change what a later read sees (funds, ordinances, a setting, an attachment, the camera pose).
//! [`TestRegistrar`] is the `register` side: it records what the mod subscribes to and declares.
//!
//! ```
//! use avenue_mod_api::testing::{TestHost, TestRegistrar};
//! use avenue_mod_api::{Command, EconomyCommand, Hook, Hooks, Money, Registrar, SimHost};
//!
//! #[derive(Default)]
//! struct Rich;
//! impl Hooks for Rich {
//!     fn register(&self, r: &mut dyn Registrar) {
//!         r.subscribe(Hook::Enabled);
//!     }
//!     fn enabled(&self, host: &mut dyn SimHost) {
//!         host.command(Command::Economy(EconomyCommand::Deposit(Money(500))));
//!     }
//! }
//!
//! let mut registrar = TestRegistrar::default();
//! Rich.register(&mut registrar);
//! assert!(registrar.subscribed(Hook::Enabled));
//!
//! let mut host = TestHost::new();
//! Rich.enabled(&mut host);
//! assert_eq!(host.commands(), [Command::Economy(EconomyCommand::Deposit(Money(500)))]);
//! assert_eq!(host.funds(), Money(500));
//! ```
//!
//! Only built for the machine the tests run on, not for `wasm32-unknown-unknown`.

use std::collections::{BTreeMap, HashMap};

use crate::abi::{self, BatchError};
use crate::attachment::{AnyAttachment, Holder};
use crate::camera::CameraPose;
use crate::command::{CameraCommand, Command, EconomyCommand, StorageCommand, UiCommand};
use crate::decide::{DecisionSet, DecisionSite};
use crate::hooks::{Hook, Hooks};
use crate::host::{SimHost, SimView};
use crate::parts::{BuildingPart, LotPart, NetworkPart, VehiclePart};
use crate::query::{Query, QueryReply};
use crate::registrar::{Registrar, SettingKind, SettingSpec, SettingValue, SystemSpec};
use crate::rules::RuleSet;
use crate::types::{
    BuildingTypeId, CellXZ, Date, JobId, JobKind, LotConfigId, Money, NetworkType, VehicleType, ZoneType,
};

/// Runs `test` with a fresh [`TestHost`].
pub fn with_host<R>(test: impl FnOnce(&mut TestHost) -> R) -> R {
    test(&mut TestHost::new())
}

/// A job a mod started.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SpawnedJob {
    pub id: JobId,
    pub kind: JobKind,
    pub input: Vec<u8>,
    pub join_after_ticks: u32,
}

/// The sim-thread host of a test: records what the mod does, answers what the test seeded.
pub struct TestHost {
    queries: Vec<(Query, QueryReply)>,
    commands: Vec<Command>,
    logs: Vec<String>,
    setting_updates: Vec<(String, SettingValue)>,
    jobs: Vec<SpawnedJob>,
    settings: BTreeMap<String, SettingValue>,
    attachments: HashMap<(Holder, String), Vec<u8>>,
    zones: HashMap<CellXZ, ZoneType>,
    ordinances: BTreeMap<u32, bool>,
    tax_rates: BTreeMap<(u32, u32), f32>,
    fundings: BTreeMap<u32, u32>,
    demands: BTreeMap<u32, f32>,
    date: Date,
    funds: Money,
    population: u32,
    population_by_wealth: [u32; 3],
    city_cells: (u32, u32),
    camera_pose: Option<CameraPose>,
    hovered: Option<CellXZ>,
    ground: Option<[f32; 3]>,
    resources: Vec<(u32, u32, u32)>,
    plugins: Vec<String>,
    rng: u32,
    next_job: u32,
    rules: RuleSet,
}

impl Default for TestHost {
    fn default() -> Self {
        TestHost {
            queries: Vec::new(),
            commands: Vec::new(),
            logs: Vec::new(),
            setting_updates: Vec::new(),
            jobs: Vec::new(),
            settings: BTreeMap::new(),
            attachments: HashMap::new(),
            zones: HashMap::new(),
            ordinances: BTreeMap::new(),
            tax_rates: BTreeMap::new(),
            fundings: BTreeMap::new(),
            demands: BTreeMap::new(),
            date: Date { day_number: 0, day: 1, month: 0, year: 2000 },
            funds: Money(0),
            population: 0,
            population_by_wealth: [0; 3],
            city_cells: (64, 64),
            camera_pose: None,
            hovered: None,
            ground: None,
            resources: Vec::new(),
            plugins: Vec::new(),
            rng: 0x2545_f491,
            next_job: 1,
            rules: RuleSet::new(),
        }
    }
}

impl TestHost {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    // --- seeding what the mod reads -----------------------------------------------------------------------------

    /// Seeds a setting the mod reads back through [`SimView::setting`].
    pub fn set_setting(&mut self, key: &str, value: SettingValue) -> &mut Self {
        self.settings.insert(key.to_owned(), value);
        self
    }
    pub fn set_bool(&mut self, key: &str, value: bool) -> &mut Self {
        self.set_setting(key, SettingValue::Bool(value))
    }
    pub fn set_i64(&mut self, key: &str, value: i64) -> &mut Self {
        self.set_setting(key, SettingValue::Int(value))
    }
    pub fn set_f64(&mut self, key: &str, value: f64) -> &mut Self {
        self.set_setting(key, SettingValue::Float(value))
    }
    pub fn set_string(&mut self, key: &str, value: &str) -> &mut Self {
        self.set_setting(key, SettingValue::Text(value.to_owned()))
    }

    /// Seeds the default of every setting a [`TestRegistrar`] saw declared, for the keys not seeded yet: what the
    /// game does for a player who never opened the settings page.
    pub fn with_defaults_of(&mut self, registrar: &TestRegistrar) -> &mut Self {
        for spec in registrar.settings() {
            self.settings.entry(spec.key.to_owned()).or_insert_with(|| default_of(spec.kind));
        }
        self
    }

    /// What [`SimView::text`] answers for `key`, as the game reads it from the mod's locale files (it seeds the
    /// typed query `Text`).
    pub fn set_text(&mut self, key: &str, text: &str) -> &mut Self {
        self.seed_query(Query::Text { key: key.to_owned() }, QueryReply::Text(Some(text.to_owned())))
    }

    /// What [`SimView::query`] answers to exactly this query; an unseeded query is `Unsupported`.
    pub fn seed_query(&mut self, query: Query, reply: QueryReply) -> &mut Self {
        self.queries.retain(|(known, _)| *known != query);
        self.queries.push((query, reply));
        self
    }

    /// Seeds a record (of the mod under test or of another mod, for a cross-mod test) on a holder.
    pub fn seed_attachment(&mut self, holder: Holder, name: &str, bytes: &[u8]) -> &mut Self {
        self.attachments.insert((holder, name.to_owned()), bytes.to_vec());
        self
    }
    pub fn set_date(&mut self, date: Date) -> &mut Self {
        self.date = date;
        self
    }
    pub fn set_funds(&mut self, funds: Money) -> &mut Self {
        self.funds = funds;
        self
    }
    pub fn set_residential_population(&mut self, population: u32) -> &mut Self {
        self.population = population;
        self
    }
    /// Seeds the residents of a wealth (1..=3).
    pub fn set_population_by_wealth(&mut self, wealth: u32, residents: u32) -> &mut Self {
        if let Some(slot) = wealth.checked_sub(1).and_then(|i| self.population_by_wealth.get_mut(i as usize)) {
            *slot = residents;
        }
        self
    }
    pub fn set_city_cells(&mut self, x: u32, z: u32) -> &mut Self {
        self.city_cells = (x, z);
        self
    }
    pub fn set_zone(&mut self, cell: CellXZ, zone: ZoneType) -> &mut Self {
        self.zones.insert(cell, zone);
        self
    }
    pub fn set_ordinance(&mut self, id: u32, active: bool) -> &mut Self {
        self.ordinances.insert(id, active);
        self
    }
    pub fn set_tax_rate(&mut self, zone: u32, wealth: u32, rate: f32) -> &mut Self {
        self.tax_rates.insert((zone, wealth), rate);
        self
    }
    pub fn set_funding(&mut self, department: u32, pct: u32) -> &mut Self {
        self.fundings.insert(department, pct);
        self
    }
    pub fn set_demand(&mut self, id: u32, value: f32) -> &mut Self {
        self.demands.insert(id, value);
        self
    }
    pub fn set_camera_pose(&mut self, pose: Option<CameraPose>) -> &mut Self {
        self.camera_pose = pose;
        self
    }
    pub fn set_hovered_cell(&mut self, cell: Option<CellXZ>) -> &mut Self {
        self.hovered = cell;
        self
    }
    /// Seeds what [`SimView::ground_at`] answers, for any window point; seed again before the next mouse event to
    /// move the cursor.
    pub fn set_ground_at(&mut self, point: Option<[f32; 3]>) -> &mut Self {
        self.ground = point;
        self
    }
    pub fn add_resource(&mut self, type_id: u32, group: u32, instance: u32) -> &mut Self {
        self.resources.push((type_id, group, instance));
        self
    }
    pub fn add_plugin_file(&mut self, name: &str) -> &mut Self {
        self.plugins.push(name.to_owned());
        self
    }
    /// Seeds the mod's random generator, so a test sees the same numbers every run.
    pub fn seed_rand(&mut self, seed: u32) -> &mut Self {
        self.rng = seed.max(1);
        self
    }

    // --- inspecting what the mod did ----------------------------------------------------------------------------

    /// Every command queued since the host was made or [`reset`](Self::reset), in order.
    #[must_use]
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }
    /// Takes the queued commands out, leaving the list empty.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }
    #[must_use]
    pub fn logs(&self) -> &[String] {
        &self.logs
    }
    /// The `SetSetting` commands the mod queued, as (key, value), in order.
    #[must_use]
    pub fn setting_updates(&self) -> &[(String, SettingValue)] {
        &self.setting_updates
    }
    #[must_use]
    pub fn jobs(&self) -> &[SpawnedJob] {
        &self.jobs
    }
    /// The city's funds now: the seed plus the deposits minus the withdrawals.
    #[must_use]
    pub fn funds(&self) -> Money {
        self.funds
    }
    /// The commands that match `pick`, e.g. `host.commands_where(|c| matches!(c, UiCommand::ShowToast { .. }))`.
    #[must_use]
    pub fn commands_where(&self, pick: impl Fn(&Command) -> bool) -> Vec<&Command> {
        self.commands.iter().filter(|c| pick(c)).collect()
    }
    /// The bytes now on a holder under a record name (seeded, or written by the mod).
    #[must_use]
    pub fn attachment_bytes(&self, holder: Holder, name: &str) -> Option<&[u8]> {
        self.attachments.get(&(holder, name.to_owned())).map(Vec::as_slice)
    }

    /// The rules the mod's commands leave ([`Command::Rules`]): the last value per kind, as the game merges them.
    #[must_use]
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    // --- running what the game runs -----------------------------------------------------------------------------

    /// Delivers an ABI v2 batch of notices ([`crate::abi`]) to `mod_` as the game would: every event to its notice
    /// method, in order, with this host lent. Answers how many events were delivered; a batch that does not decode,
    /// or names a hook that is not batchable, stops there with the error.
    pub fn deliver_batch(&mut self, mod_: &dyn Hooks, batch: &[u8]) -> Result<usize, BatchError> {
        abi::deliver_batch(mod_, self, batch)
    }

    /// The answer the game reads at a numeric decision site: `current` (the game's own) folded through the mods
    /// that declared `site` ([`Registrar::decide`]), in load order, each getting the previous answer.
    #[must_use]
    pub fn decide(&self, mods: &[&dyn Hooks], site: DecisionSite, args: [i64; 4], current: i64) -> i64 {
        mods.iter()
            .filter(|m| TestRegistrar::of(**m).decides(site))
            .fold(current, |answer, m| m.decide(site, args, answer))
    }

    /// The answer the game reads at a byte decision site: `input` folded through the mods that declared `site`, in
    /// load order, each getting the previous answer; a mod that answers `None` leaves it. `None` when no mod changed
    /// the game's bytes.
    #[must_use]
    pub fn decide_bytes(&self, mods: &[&dyn Hooks], site: DecisionSite, input: &[u8]) -> Option<Vec<u8>> {
        mods.iter()
            .filter(|m| TestRegistrar::of(**m).decides(site))
            .fold(None, |answer, m| m.decide_bytes(site, answer.as_deref().unwrap_or(input)).or(answer))
    }

    /// Forgets the commands, logs, setting updates and jobs; keeps what was seeded and what the commands changed.
    pub fn reset(&mut self) {
        self.commands.clear();
        self.logs.clear();
        self.setting_updates.clear();
        self.jobs.clear();
    }

    fn apply(&mut self, c: &Command) {
        match c {
            Command::Batch(commands) => {
                for command in commands {
                    self.apply(command);
                }
            }
            Command::Rules(rule) => self.rules.apply(rule),
            Command::Economy(EconomyCommand::Deposit(m)) => self.funds = Money(self.funds.0.saturating_add(m.0)),
            Command::Economy(EconomyCommand::Withdraw(m)) => self.funds = Money(self.funds.0.saturating_sub(m.0)),
            Command::Storage(StorageCommand::SetAttachment { holder, name, bytes }) => {
                self.attachments.insert((*holder, name.to_string()), bytes.clone());
            }
            Command::Storage(StorageCommand::ClearAttachment { holder, name }) => {
                self.attachments.remove(&(*holder, name.to_string()));
            }
            Command::Economy(EconomyCommand::SetTaxRate { zone, wealth, rate }) => {
                self.tax_rates.insert((*zone, *wealth), *rate);
            }
            Command::Economy(EconomyCommand::SetFunding { department, pct }) => {
                self.fundings.insert(*department, *pct);
            }
            Command::Economy(EconomyCommand::SetOrdinance { id, enabled }) => {
                self.ordinances.insert(*id, *enabled);
            }
            Command::Camera(CameraCommand::SetPose(pose)) => self.camera_pose = Some(*pose),
            Command::Ui(UiCommand::SetSetting { key, value }) => {
                self.settings.insert(key.clone(), value.clone());
                self.setting_updates.push((key.clone(), value.clone()));
            }
            _ => {}
        }
    }
}

fn default_of(kind: SettingKind) -> SettingValue {
    match kind {
        SettingKind::Bool { default } => SettingValue::Bool(default),
        SettingKind::Int { default, .. } => SettingValue::Int(default),
        SettingKind::Float { default, .. } => SettingValue::Float(default),
        SettingKind::Text { default } => SettingValue::Text(default.to_owned()),
        SettingKind::Choice { default, .. } => SettingValue::Int(i64::try_from(default).unwrap_or(0)),
    }
}

impl SimView for TestHost {
    fn query(&self, q: &Query) -> QueryReply {
        self.queries.iter().find(|(known, _)| known == q).map_or(QueryReply::Unsupported, |(_, reply)| reply.clone())
    }

    fn date(&self) -> Date {
        self.date
    }
    fn funds(&self) -> Money {
        self.funds
    }
    fn residential_population(&self) -> u32 {
        self.population
    }
    fn city_cells(&self) -> (u32, u32) {
        self.city_cells
    }
    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        self.zones.get(&cell).copied()
    }
    fn setting(&self, key: &str) -> Option<SettingValue> {
        self.settings.get(key).cloned()
    }
    fn attachment(&self, holder: Holder, name: &str) -> Option<Vec<u8>> {
        self.attachments.get(&(holder, name.to_owned())).cloned()
    }
    fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
        self.tax_rates.get(&(zone, wealth)).copied()
    }
    fn funding(&self, department: u32) -> Option<u32> {
        self.fundings.get(&department).copied()
    }
    fn ordinance_active(&self, id: u32) -> bool {
        self.ordinances.get(&id).copied().unwrap_or(false)
    }
    fn demand(&self, id: u32) -> f32 {
        self.demands.get(&id).copied().unwrap_or(0.0)
    }
    fn population_by_wealth(&self, wealth: u32) -> u32 {
        wealth.checked_sub(1).and_then(|i| self.population_by_wealth.get(i as usize)).copied().unwrap_or(0)
    }
    fn camera_pose(&self) -> Option<CameraPose> {
        self.camera_pose
    }
    fn hovered_cell(&self) -> Option<CellXZ> {
        self.hovered
    }
    fn ground_at(&self, _x: f32, _y: f32) -> Option<[f32; 3]> {
        self.ground
    }
    fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
        self.resources.contains(&(type_id, group, instance))
    }
    fn plugin_file_loaded(&self, name_part: &str) -> bool {
        let part = name_part.to_ascii_lowercase();
        !part.is_empty() && self.plugins.iter().any(|p| p.to_ascii_lowercase().contains(&part))
    }
}

impl SimHost for TestHost {
    fn command(&mut self, c: Command) {
        self.apply(&c);
        self.commands.push(c);
    }
    fn rand(&mut self) -> u32 {
        // xorshift32: the mod's own generator, here repeatable.
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }
    fn log(&mut self, line: &str) {
        self.logs.push(line.to_owned());
    }
    fn spawn_job(&mut self, kind: JobKind, input: &[u8], join_after_ticks: u32) -> JobId {
        let id = JobId(self.next_job);
        self.next_job += 1;
        self.jobs.push(SpawnedJob { id, kind, input: input.to_vec(), join_after_ticks });
        id
    }
}

/// The registration side of a test: what `Hooks::register` declared.
#[derive(Default)]
pub struct TestRegistrar {
    hooks: Vec<Hook>,
    shares: Vec<f32>,
    attachments: Vec<(&'static str, &'static str)>,
    settings: Vec<SettingSpec>,
    job_kinds: Vec<JobKind>,
    systems: Vec<SystemSpec>,
    lot_parts: Vec<LotConfigId>,
    building_parts: Vec<BuildingTypeId>,
    network_parts: Vec<NetworkType>,
    vehicle_parts: Vec<VehicleType>,
    immediates: Vec<Hook>,
    decisions: DecisionSet,
}

impl TestRegistrar {
    /// Calls `mod_.register` on a fresh registrar.
    #[must_use]
    pub fn of(mod_: &dyn Hooks) -> Self {
        let mut r = Self::default();
        mod_.register(&mut r);
        r
    }
    #[must_use]
    pub fn hooks(&self) -> &[Hook] {
        &self.hooks
    }
    #[must_use]
    pub fn subscribed(&self, hook: Hook) -> bool {
        self.hooks.contains(&hook)
    }
    #[must_use]
    pub fn shares(&self) -> &[f32] {
        &self.shares
    }
    /// The (mod id, record name) of each attachment type registered.
    #[must_use]
    pub fn attachments(&self) -> &[(&'static str, &'static str)] {
        &self.attachments
    }
    #[must_use]
    pub fn settings(&self) -> &[SettingSpec] {
        &self.settings
    }
    #[must_use]
    pub fn job_kinds(&self) -> &[JobKind] {
        &self.job_kinds
    }
    #[must_use]
    pub fn systems(&self) -> &[SystemSpec] {
        &self.systems
    }
    /// How many lot, building, network and vehicle parts were registered, in that order.
    #[must_use]
    pub fn part_counts(&self) -> (usize, usize, usize, usize) {
        (self.lot_parts.len(), self.building_parts.len(), self.network_parts.len(), self.vehicle_parts.len())
    }
    /// The hooks the mod asked to get immediately ([`Registrar::immediate`]), in call order.
    #[must_use]
    pub fn immediates(&self) -> &[Hook] {
        &self.immediates
    }
    #[must_use]
    pub fn is_immediate(&self, hook: Hook) -> bool {
        self.immediates.contains(&hook)
    }
    /// The decision sites the mod declared ([`Registrar::decide`]).
    #[must_use]
    pub fn decisions(&self) -> DecisionSet {
        self.decisions
    }
    #[must_use]
    pub fn decides(&self, site: DecisionSite) -> bool {
        self.decisions.contains(site)
    }
}

impl Registrar for TestRegistrar {
    fn subscribe(&mut self, hook: Hook) {
        self.hooks.push(hook);
    }
    fn share(&mut self, fraction_of_tick: f32) {
        self.shares.push(fraction_of_tick);
    }
    fn attachment(&mut self, t: &'static dyn AnyAttachment) {
        self.attachments.push((t.mod_id(), t.name()));
    }
    fn setting(&mut self, s: SettingSpec) {
        self.settings.push(s);
    }
    fn job_kind(&mut self, kind: JobKind) {
        self.job_kinds.push(kind);
    }
    fn system(&mut self, s: SystemSpec) {
        self.systems.push(s);
    }
    fn lot_part(&mut self, lot: LotConfigId, _part: Box<dyn LotPart>) {
        self.lot_parts.push(lot);
    }
    fn building_part(&mut self, building: BuildingTypeId, _part: Box<dyn BuildingPart>) {
        self.building_parts.push(building);
    }
    fn network_part(&mut self, network: NetworkType, _part: Box<dyn NetworkPart>) {
        self.network_parts.push(network);
    }
    fn vehicle_part(&mut self, vehicle: VehicleType, _part: Box<dyn VehiclePart>) {
        self.vehicle_parts.push(vehicle);
    }
    fn immediate(&mut self, hook: Hook) {
        self.immediates.push(hook);
    }
    fn decide(&mut self, sites: &[DecisionSite]) {
        self.decisions = self.decisions.union(DecisionSet::of(sites));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::CameraMode;
    use crate::command::CheatCommand;
    use crate::events::{CheatCodeEvent, TickEvent};
    use crate::ui::{HudAnchor, HudSpec, KeybindingSpec, PanelSpec, ToolbarButtonSpec};

    /// A small mod that touches most of what the harness records.
    #[derive(Default)]
    struct Sample;

    impl Hooks for Sample {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::Enabled);
            r.subscribe(Hook::CheatCode);
            r.share(0.1);
            r.setting(SettingSpec {
                key: "bonus",
                label: "Bonus",
                kind: SettingKind::Int { default: 7, min: 0, max: 100 },
            });
            r.setting(SettingSpec {
                key: "style",
                label: "Style",
                kind: SettingKind::Choice { default: 1, options: &["a", "b"] },
            });
            r.setting(SettingSpec { key: "on", label: "On", kind: SettingKind::Bool { default: true } });
        }

        fn enabled(&self, host: &mut dyn SimHost) {
            let bonus = match host.setting("bonus") {
                Some(SettingValue::Int(v)) => v,
                _ => -1,
            };
            host.log(&format!("enabled with bonus {bonus}"));
            host.command(Command::Economy(EconomyCommand::Deposit(Money(bonus))));
            host.command(Command::Economy(EconomyCommand::SetOrdinance { id: 0x42, enabled: true }));
            host.command(Command::Camera(CameraCommand::SetMode(CameraMode::Free)));
            host.command(Command::Ui(UiCommand::RegisterHud(HudSpec {
                id: "hud".into(),
                anchor: HudAnchor::TopRight,
                widgets: vec![],
            })));
            host.command(Command::Ui(UiCommand::RegisterPanel(PanelSpec {
                id: "main".into(),
                title: "Main".into(),
                tabs: vec![],
                width: 100,
                height: 100,
                open: false,
            })));
            host.command(Command::Ui(UiCommand::RegisterToolbarButton(ToolbarButtonSpec {
                id: "b".into(),
                label: "B".into(),
                tooltip: "t".into(),
                icon_tgi: None,
            })));
            host.command(Command::Ui(UiCommand::RegisterKeybinding(KeybindingSpec {
                id: "k".into(),
                key: 77,
                modifiers: 0,
                label: "K".into(),
            })));
            host.command(Command::Cheat(CheatCommand::Register { code: "hello".into(), help: "h".into() }));
        }

        fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
            if host.ordinance_active(0x42) {
                host.command(Command::Economy(EconomyCommand::Withdraw(Money(1))));
            }
            let roll = host.rand();
            host.log(&format!("roll {roll}"));
        }

        fn cheat_code(&self, host: &mut dyn SimHost, e: &mut CheatCodeEvent) {
            host.command(Command::Ui(UiCommand::ShowToast { text: format!("hi {}", e.args), seconds: 2.0 }));
            host.command(Command::Ui(UiCommand::SetSetting { key: "bonus".into(), value: SettingValue::Int(9) }));
        }
    }

    #[test]
    fn the_registrar_records_what_a_mod_declares() {
        let r = TestRegistrar::of(&Sample);
        assert_eq!(r.hooks(), [Hook::Enabled, Hook::CheatCode]);
        assert!(r.subscribed(Hook::CheatCode));
        assert!(!r.subscribed(Hook::Tick));
        assert_eq!(r.shares(), [0.1]);
        assert_eq!(r.settings().len(), 3);
        assert_eq!(r.settings()[0].key, "bonus");
        assert_eq!(r.part_counts(), (0, 0, 0, 0));
    }

    #[test]
    fn a_seeded_setting_is_read_back_and_drives_the_commands() {
        let mut host = TestHost::new();
        host.set_i64("bonus", 250);
        Sample.enabled(&mut host);
        assert_eq!(host.logs(), ["enabled with bonus 250"]);
        assert_eq!(host.commands()[0], Command::Economy(EconomyCommand::Deposit(Money(250))));
        assert_eq!(host.funds(), Money(250));
    }

    #[test]
    fn without_a_seed_the_setting_is_absent_and_defaults_come_from_the_registrar() {
        let mut host = TestHost::new();
        assert_eq!(host.setting("bonus"), None);
        host.with_defaults_of(&TestRegistrar::of(&Sample));
        assert_eq!(host.setting("bonus"), Some(SettingValue::Int(7)));
        assert_eq!(host.setting("style"), Some(SettingValue::Int(1)), "a choice reads as its index");
        assert_eq!(host.setting("on"), Some(SettingValue::Bool(true)));
        // A seed made before wins over the default.
        let mut host = TestHost::new();
        host.set_i64("bonus", 1).with_defaults_of(&TestRegistrar::of(&Sample));
        assert_eq!(host.setting("bonus"), Some(SettingValue::Int(1)));
    }

    #[test]
    fn typed_seeds_read_back_as_their_kind() {
        let mut host = TestHost::new();
        host.set_bool("a", true).set_i64("b", -3).set_f64("c", 1.5).set_string("d", "x");
        assert_eq!(host.setting("a"), Some(SettingValue::Bool(true)));
        assert_eq!(host.setting("b"), Some(SettingValue::Int(-3)));
        assert_eq!(host.setting("c"), Some(SettingValue::Float(1.5)));
        assert_eq!(host.setting("d"), Some(SettingValue::Text("x".into())));
    }

    #[test]
    fn every_ui_registration_is_captured_in_order() {
        let host = &mut TestHost::new();
        Sample.enabled(host);
        let kinds: Vec<&str> = host
            .commands()
            .iter()
            .map(|c| match c {
                Command::Economy(EconomyCommand::Deposit(_)) => "deposit",
                Command::Economy(EconomyCommand::SetOrdinance { .. }) => "ordinance",
                Command::Camera(CameraCommand::SetMode(_)) => "camera",
                Command::Ui(UiCommand::RegisterHud(_)) => "hud",
                Command::Ui(UiCommand::RegisterPanel(_)) => "panel",
                Command::Ui(UiCommand::RegisterToolbarButton(_)) => "toolbar",
                Command::Ui(UiCommand::RegisterKeybinding(_)) => "key",
                Command::Cheat(CheatCommand::Register { .. }) => "cheat",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["deposit", "ordinance", "camera", "hud", "panel", "toolbar", "key", "cheat"]);
    }

    #[test]
    fn applied_commands_change_what_a_later_read_sees() {
        let mut host = TestHost::new();
        host.set_i64("bonus", 7);
        assert!(!host.ordinance_active(0x42));
        Sample.enabled(&mut host);
        assert!(host.ordinance_active(0x42));
        host.reset();
        assert!(host.commands().is_empty() && host.logs().is_empty());
        Sample.tick(&mut host, &mut TickEvent { date: Date::default(), speed: 1 });
        assert_eq!(host.commands(), [Command::Economy(EconomyCommand::Withdraw(Money(1)))]);
        assert_eq!(host.funds(), Money(7 - 1), "reset keeps the funds the commands changed");
    }

    #[test]
    fn set_setting_commands_are_recorded_and_applied() {
        let mut host = TestHost::new();
        Sample.cheat_code(&mut host, &mut CheatCodeEvent { code: "hello".into(), args: "world".into() });
        assert_eq!(host.setting_updates(), [("bonus".to_owned(), SettingValue::Int(9))]);
        assert_eq!(host.setting("bonus"), Some(SettingValue::Int(9)));
        let toasts = host.commands_where(|c| matches!(c, Command::Ui(UiCommand::ShowToast { .. })));
        assert_eq!(toasts, [&Command::Ui(UiCommand::ShowToast { text: "hi world".into(), seconds: 2.0 })]);
        host.reset();
        assert!(host.setting_updates().is_empty());
    }

    #[test]
    fn attachments_seeded_or_written_are_visible_and_clearable() {
        let mut host = TestHost::new();
        host.seed_attachment(Holder::City, "other.note", b"hi");
        assert_eq!(host.attachment(Holder::City, "other.note"), Some(b"hi".to_vec()));
        host.command(Command::Storage(StorageCommand::SetAttachment {
            holder: Holder::City,
            name: "mine".into(),
            bytes: vec![1, 2],
        }));
        assert_eq!(host.attachment_bytes(Holder::City, "mine"), Some(&[1u8, 2][..]));
        host.command(Command::Storage(StorageCommand::ClearAttachment { holder: Holder::City, name: "mine".into() }));
        assert_eq!(host.attachment(Holder::City, "mine"), None);
    }

    #[test]
    fn the_random_generator_is_repeatable_per_seed() {
        let roll = |seed| {
            with_host(|h| {
                h.seed_rand(seed);
                (h.rand(), h.rand())
            })
        };
        assert_eq!(roll(5), roll(5));
        assert_ne!(roll(5), roll(6));
    }

    #[test]
    fn jobs_get_increasing_ids_and_are_recorded() {
        let mut host = TestHost::new();
        let a = host.spawn_job(JobKind(1), b"x", 3);
        let b = host.spawn_job(JobKind(2), b"", 0);
        assert_ne!(a, b);
        assert_eq!(host.jobs()[0], SpawnedJob { id: a, kind: JobKind(1), input: b"x".to_vec(), join_after_ticks: 3 });
    }

    #[test]
    fn world_reads_default_and_seed() {
        let mut host = TestHost::new();
        assert_eq!(host.population_by_wealth(2), 0);
        host.set_population_by_wealth(2, 40)
            .set_demand(0x1010, 0.5)
            .set_tax_rate(1, 1, 9.0)
            .add_plugin_file("NetworkAddonMod.dll");
        assert_eq!(host.population_by_wealth(2), 40);
        assert_eq!(host.population_by_wealth(0), 0);
        assert_eq!(host.demand(0x1010), 0.5);
        assert_eq!(host.tax_rate(1, 1), Some(9.0));
        assert!(host.plugin_file_loaded("networkaddon"));
        assert!(!host.plugin_file_loaded(""));
        host.set_zone(CellXZ { x: 1, z: 2 }, ZoneType(3));
        assert_eq!(host.zone_at(CellXZ { x: 1, z: 2 }), Some(ZoneType(3)));
        assert_eq!(host.zone_at(CellXZ { x: 0, z: 0 }), None);
    }

    #[test]
    fn the_ground_point_is_none_until_seeded() {
        let mut host = TestHost::new();
        assert_eq!(host.ground_at(10.0, 20.0), None);
        host.set_ground_at(Some([32.0, 270.0, 48.0]));
        assert_eq!(host.ground_at(10.0, 20.0), Some([32.0, 270.0, 48.0]));
        host.set_ground_at(None);
        assert_eq!(host.ground_at(10.0, 20.0), None);
    }
}
