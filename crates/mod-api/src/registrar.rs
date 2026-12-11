//! What a mod declares when it registers.

use crate::attachment::AnyAttachment;
use crate::decide::DecisionSite;
use crate::hooks::Hook;
use crate::parts::{BuildingPart, LotPart, NetworkPart, VehiclePart};
use crate::types::{BuildingTypeId, JobKind, LotConfigId, NetworkType, VehicleType};

/// A unit of work the game runs each step; it may replace another mod's or the game's system of that name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SystemSpec {
    pub name: &'static str,
    pub replaces: Option<&'static str>,
}

/// A setting a mod declares for its settings page.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SettingSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: SettingKind,
}

/// The kind of a setting and its default. A `Choice` is read as `SettingValue::Int` holding the option index.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SettingKind {
    Bool { default: bool },
    Int { default: i64, min: i64, max: i64 },
    Float { default: f64, min: f64, max: f64 },
    Text { default: &'static str },
    Choice { default: usize, options: &'static [&'static str] },
}

/// The value of a setting.
#[derive(Clone, PartialEq, Debug)]
pub enum SettingValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

/// What `Hooks::register` declares to. The runtime of `mods` implements it.
pub trait Registrar {
    /// Asks for the calls of one hook.
    fn subscribe(&mut self, hook: Hook);
    /// The share of a tick's time the mod asks for, per step.
    fn share(&mut self, fraction_of_tick: f32);
    fn attachment(&mut self, t: &'static dyn AnyAttachment);
    fn setting(&mut self, s: SettingSpec);
    fn job_kind(&mut self, kind: JobKind);
    fn system(&mut self, s: SystemSpec);
    fn lot_part(&mut self, lot: LotConfigId, part: Box<dyn LotPart>);
    fn building_part(&mut self, building: BuildingTypeId, part: Box<dyn BuildingPart>);
    fn network_part(&mut self, network: NetworkType, part: Box<dyn NetworkPart>);
    fn vehicle_part(&mut self, vehicle: VehicleType, part: Box<dyn VehiclePart>);
    /// API 1.1: asks for every event of the notice `hook` as it happens, one call each. Without it, a host may
    /// gather the notices a mod gets within a tick and deliver them together at the next tick, in order. Has no
    /// effect on a hook that is not a notice; a host that does not batch ignores it.
    fn immediate(&mut self, _hook: Hook) {}
    /// API 1.1: asks to be consulted at these decision sites ([`Hooks::decide`](crate::Hooks::decide)). A site the
    /// mod does not declare is never asked of it, so it costs the game nothing. Calls add up.
    fn decide(&mut self, _sites: &[DecisionSite]) {}
}
