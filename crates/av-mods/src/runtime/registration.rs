//! What a mod declares when it registers: the hooks it listens to, its share, its attachments, settings, job
//! kinds and systems, and the Parts it attaches (native mods only).

use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{
    AnyAttachment, BuildingPart, BuildingTypeId, DecisionSet, DecisionSite, Hook, JobKind, LotConfigId, LotPart,
    NetworkPart, NetworkType, Registrar, SettingDef, SettingSpec, SystemSpec, VehiclePart, VehicleType,
};

use super::state::HookSet;
use crate::settings::Field;

/// The declarations the host keeps after registration. The wasm side fills one from a guest's `declare` calls.
#[derive(Default)]
pub(crate) struct Registration {
    pub subscribed: HookSet,
    /// The notice hooks the mod asked to get one call per event for (`Registrar::immediate`), rather than the
    /// notices of a tick gathered and delivered together.
    pub immediate: HookSet,
    /// The decision sites the mod answers (`Registrar::decide`), folded through `Hooks::decide` in load order.
    pub decisions: DecisionSet,
    pub share: Option<f32>,
    /// (mod id, name), as declared.
    pub attachments: Vec<(String, String)>,
    pub settings: Vec<Field>,
    /// What `Hooks::settings_schema` answered (for a wasm mod, read in the sandbox), unchecked.
    pub declared_settings: Vec<SettingDef>,
    pub job_kinds: Vec<JobKind>,
    /// (name, replaces).
    pub systems: Vec<(String, Option<String>)>,
    /// The providers a wasm module declared (declaration 6), each tied to one of its replacements in `systems`.
    pub providers: Vec<avenue_mod_api::provider::schema::ProviderDecl>,
    /// The object handlers the mod declared (`Registrar::object_handler`, declaration 7), in order: what the object
    /// sites deliver `ObjectChanged` records for. They live and die with this load of the mod.
    pub object_handlers: Vec<ObjectHandlerSpec>,
    /// The versioned interfaces the mod takes messages on (`Registrar::interface_handler`, declaration 8), as
    /// (name, major), without repeats: an interface its manifest lists is delivered only when it is here.
    pub interface_handlers: Vec<(String, u16)>,
}

impl Registration {
    /// Keeps an object handler; the mod is subscribed to `ObjectChanged`, which carries its records (and needs the
    /// capability the hook needs).
    pub fn add_object_handler(&mut self, spec: ObjectHandlerSpec) {
        self.subscribed.insert(Hook::ObjectChanged);
        self.object_handlers.push(spec);
    }

    /// Opts in to the messages of `interface@major`; the mod is subscribed to `InterfaceMessages`, which carries them.
    pub fn add_interface_handler(&mut self, interface: String, major: u16) {
        self.subscribed.insert(Hook::InterfaceMessages);
        if !self.interface_handlers.iter().any(|(name, seen)| *name == interface && *seen == major) {
            self.interface_handlers.push((interface, major));
        }
    }
}

/// The Parts a native mod attached, by the kind of object.
#[derive(Default)]
pub(crate) struct DeclaredParts {
    pub lots: Vec<(LotConfigId, Box<dyn LotPart>)>,
    pub buildings: Vec<(BuildingTypeId, Box<dyn BuildingPart>)>,
    pub networks: Vec<(NetworkType, Box<dyn NetworkPart>)>,
    pub vehicles: Vec<(VehicleType, Box<dyn VehiclePart>)>,
}

/// The `Registrar` a native mod registers into.
#[derive(Default)]
pub(crate) struct Collector {
    pub registration: Registration,
    pub parts: DeclaredParts,
}

impl Registrar for Collector {
    fn subscribe(&mut self, hook: Hook) {
        self.registration.subscribed.insert(hook);
    }

    fn share(&mut self, fraction_of_tick: f32) {
        self.registration.share = Some(fraction_of_tick);
    }

    fn immediate(&mut self, hook: Hook) {
        self.registration.immediate.insert(hook);
    }

    fn decide(&mut self, sites: &[DecisionSite]) {
        self.registration.decisions = self.registration.decisions.union(DecisionSet::of(sites));
    }

    fn object_handler(&mut self, spec: ObjectHandlerSpec) {
        self.registration.add_object_handler(spec);
    }

    fn interface_handler(&mut self, interface: &str, major: u16) {
        self.registration.add_interface_handler(interface.to_owned(), major);
    }

    fn attachment(&mut self, t: &'static dyn AnyAttachment) {
        self.registration.attachments.push((t.mod_id().to_owned(), t.name().to_owned()));
    }

    fn setting(&mut self, s: SettingSpec) {
        self.registration.settings.push(Field::from(s));
    }

    fn job_kind(&mut self, kind: JobKind) {
        self.registration.job_kinds.push(kind);
    }

    fn system(&mut self, s: SystemSpec) {
        self.registration.systems.push((s.name.to_owned(), s.replaces.map(str::to_owned)));
    }

    fn lot_part(&mut self, lot: LotConfigId, part: Box<dyn LotPart>) {
        self.parts.lots.push((lot, part));
    }

    fn building_part(&mut self, building: BuildingTypeId, part: Box<dyn BuildingPart>) {
        self.parts.buildings.push((building, part));
    }

    fn network_part(&mut self, network: NetworkType, part: Box<dyn NetworkPart>) {
        self.parts.networks.push((network, part));
    }

    fn vehicle_part(&mut self, vehicle: VehicleType, part: Box<dyn VehiclePart>) {
        self.parts.vehicles.push((vehicle, part));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: the hooks a mod asks to get immediately are kept beside its subscriptions, and no other.
    /// Why: a host that gathers notices must know which ones the mod wants one by one.
    #[test]
    fn immediate_requests_are_kept() {
        let mut collector = Collector::default();
        collector.subscribe(Hook::CommuteTrip);
        collector.immediate(Hook::CommuteTrip);
        assert!(collector.registration.immediate.contains(Hook::CommuteTrip));
        assert!(!collector.registration.immediate.contains(Hook::Month));
        assert!(collector.registration.subscribed.contains(Hook::CommuteTrip));
    }

    /// Behaviour: the decision sites of several `decide` calls add up. Why: a mod may declare them in pieces.
    #[test]
    fn decision_sites_add_up() {
        let mut collector = Collector::default();
        collector.decide(&[DecisionSite::CursorType]);
        collector.decide(&[DecisionSite::FerryCanPass]);
        let sites = collector.registration.decisions;
        assert!(sites.contains(DecisionSite::CursorType) && sites.contains(DecisionSite::FerryCanPass));
        assert!(!sites.contains(DecisionSite::PortStageSwap));
    }
}
