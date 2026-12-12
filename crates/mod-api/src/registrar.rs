//! What a mod declares when it registers.

use crate::attachment::AnyAttachment;
use crate::decide::DecisionSite;
use crate::events::ObjectKind;
use crate::hooks::Hook;
use crate::parts::{BuildingPart, LotPart, NetworkPart, VehiclePart};
use crate::types::{BuildingTypeId, JobKind, LotConfigId, NetworkType, VehicleType};
use crate::wire::{Wire, WireError};

/// A unit of work the game runs each step; it may replace another mod's or the game's system of that name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SystemSpec {
    pub name: &'static str,
    pub replaces: Option<&'static str>,
}

/// API 1.3: what one object handler selects ([`Registrar::object_handler`]). Each change of an object of `kind`
/// whose type passes `type_filter` and whose change has its bit in `events` ([`crate::object_events`]) reaches the
/// mod as one [`ObjectChangeEvent`](crate::ObjectChangeEvent) carrying `handler`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ObjectHandlerSpec {
    /// The mod's own id for the handler, given back in every record. Ids with the top bit set are the SDK's (the
    /// guest's Part adapters use them).
    pub handler: u32,
    pub kind: ObjectKind,
    /// Only objects of this type (lot configuration, building type, network type, vehicle type); `None` for all.
    pub type_filter: Option<u32>,
    /// The changes it gets: a mask of [`crate::object_events`] bits.
    pub events: u8,
}

impl Wire for ObjectHandlerSpec {
    fn encode(&self, out: &mut Vec<u8>) {
        self.handler.encode(out);
        (self.kind as u8).encode(out);
        self.type_filter.encode(out);
        self.events.encode(out);
    }

    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let handler = u32::decode(input)?;
        let kind = u8::decode(input)?;
        let kind = ObjectKind::from_u8(kind).ok_or(WireError::BadTag(kind))?;
        Ok(ObjectHandlerSpec { handler, kind, type_filter: Option::decode(input)?, events: u8::decode(input)? })
    }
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
    /// API 1.3: asks for the changes of the objects `spec` selects, through
    /// [`Hooks::object_changed`](crate::Hooks::object_changed) (hook 78). Lots, buildings and networks need the
    /// `sim-read` capability, vehicles also `traffic`. Calls add up; a host without object events ignores it.
    fn object_handler(&mut self, _spec: ObjectHandlerSpec) {}
    /// API 1.3: takes the messages on the versioned interface `interface@major` through
    /// [`Hooks::interface_messages`](crate::Hooks::interface_messages) (hook 80). Only an interface the manifest lists
    /// in `[[interfaces]]` (provided or used) is delivered; without this call none is. Calls add up.
    fn interface_handler(&mut self, _interface: &str, _major: u16) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{from_bytes, to_bytes};

    /// Behaviour: a handler declaration encodes as the handler (`u32`), the kind byte, the optional type filter
    /// (tag byte then `u32`) and the event mask; a kind byte no kind has is refused.
    /// Why: these are the bytes of declaration 7, which the host decodes; they are frozen once shipped.
    #[test]
    fn object_handler_spec_golden_bytes() {
        let spec = ObjectHandlerSpec { handler: 7, kind: ObjectKind::Lot, type_filter: Some(0x1234), events: 0b0101 };
        let bytes = to_bytes(&spec);
        assert_eq!(bytes, [7, 0, 0, 0, 0, 1, 0x34, 0x12, 0, 0, 0b0101]);
        assert_eq!(from_bytes::<ObjectHandlerSpec>(&bytes), Ok(spec));
        let any = ObjectHandlerSpec { handler: 1, kind: ObjectKind::Vehicle, type_filter: None, events: 1 };
        assert_eq!(to_bytes(&any), [1, 0, 0, 0, 3, 0, 1]);
        assert_eq!(from_bytes::<ObjectHandlerSpec>(&[1, 0, 0, 0, 9, 0, 1]), Err(WireError::BadTag(9)));
    }
}
