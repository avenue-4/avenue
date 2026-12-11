//! [`World`]: one isolated game context for a test, built with [`World::builder`].
//!
//! What each part wraps (docs/ARCHITECTURE-TARGET.md section 9). The World makes its own game
//! context (`av_api::services::Ctx`) and enters it until it drops:
//! - the slot setters: the SL slots of that context (`ctx().set_*` of
//!   `av_api::services::ctx()`); from `build` on the context records every slot write and which
//!   `SL::On`* function made it ([`World::slot_sets`]); dropping the World leaves its scopes;
//! - `.service(sid, obj)`: a service face of the context (`ctx().service`, which
//!   `sl::system_service` and `sl::get_system_service` ask first);
//! - `.classes(..)`, [`World::create`]: `AddCls` on the root director of the World's framework, so
//!   COM()->GetClassObject (`ctx().create` and the game's own lookups) creates them;
//! - `.bus()`, `send/post/sent/subscriptions`: `MessageServer2` (see `bus.rs`);
//! - `.resources(Dat::Game)`: the shipped `.dat` archives read by TGI (`persist::PersistResourceManager`),
//!   installed as `SL::spRM` with the factories of `.resource_factory`;
//! - `tick/idle`: the av_base framework's tick and idle lists (`Framework::on_tick`/`on_idle`).
//!
//! Every World lives on its test's thread (the context and the framework are per thread), so
//! tests running in parallel do not see each other.

use framework::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use av_api::services::{self, Ctx};
use av_api::sl;
use av_base::Framework;
use framework::Object;
use framework::object::InterfaceId;

use crate::bus::{BusService, Msg, Probe, RecordingServer, SID_MESSAGE_SERVER2, Sent};

/// One class a domain crate registers: its CLSID and `COM_Create<Class>` (`framework::class_registry::ComClass`).
/// A crate lists its classes as `pub const CLASSES: &[ComClass]`; the type is framework's, so the
/// crate does not depend on this one.
pub type Class = framework::class_registry::ComClass;

/// The shipped data a World reads.
#[derive(Clone, Debug)]
pub enum Dat {
    /// Every top-level `.dat` of the installed game's `GameData` (`SimCity_1..5`, EP1, Sound, Intro),
    /// by file name; a key in a later file replaces an earlier one.
    Game,
    /// One `.dat` of `GameData`, by file name (`Dat::File("SimCity_1.dat")`).
    File(&'static str),
}

impl Dat {
    /// The `GameData` directory of the Steam install (`AVENUE_GAMEDATA` overrides it).
    pub fn game_data() -> PathBuf {
        if let Ok(p) = std::env::var("AVENUE_GAMEDATA") {
            return PathBuf::from(p);
        }
        // The platform's default Steam location (framework::install_dir); a missing install
        // gives a path that does not exist, so the real-data tests skip.
        framework::install_dir::default_game_data_dir()
            .or_else(|| framework::install_dir::default_game_data_candidates().into_iter().next())
            .unwrap_or_default()
    }

    /// The English locale archive of the install, found the way the game loads it: the language
    /// folder `English/SimCityLocale.dat` (the Mac and retail layouts, loaded with the language
    /// directory's `*.dat`) or, in the Steam Windows layout that has no language folders, the
    /// `SimCityLocale.dat` beside `SimCity_1.dat` (loaded with the data directory's `*.dat`). Names
    /// match without regard to case, as on the case-insensitive file systems the game ships on
    /// (Steam writes `SimCityLocale.DAT`).
    /// Steam replaces the root archive with the language chosen for the game, so a root archive
    /// counts as English only when Steam's manifest of the install does not name another language.
    pub fn english_locale() -> Result<PathBuf, LocaleError> {
        english_locale_in(&Dat::game_data())
    }

    /// Whether the files are there (a test on real data skips without them). Under the merge gate
    /// (`AVENUE_NO_SKIP` set to anything but empty or `0`, the same rule as `av_test::skips_fail`,
    /// repeated here because this crate sits below av-test) a missing install panics instead, so a
    /// skipped test cannot pass the gate with nothing run.
    pub fn installed(&self) -> bool {
        let found = !self.paths().is_empty();
        if let Err(why) = gate_missing(found, no_skip_gate(), self) {
            panic!("{why}");
        }
        found
    }

    fn paths(&self) -> Vec<PathBuf> {
        let dir = Dat::game_data();
        match self {
            Dat::File(name) => {
                let p = dir.join(name);
                if p.is_file() { vec![p] } else { Vec::new() }
            }
            Dat::Game => {
                let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .map(|rd| {
                        rd.filter_map(|e| e.ok().map(|e| e.path()))
                            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dat")))
                            .collect()
                    })
                    .unwrap_or_default();
                v.sort();
                v
            }
        }
    }
}

/// True when the merge gate is on: `AVENUE_NO_SKIP` is set to anything but empty or `0`.
fn no_skip_gate() -> bool {
    std::env::var("AVENUE_NO_SKIP").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The skip decision of [`Dat::installed`] for a given gate state: `Err` with the message when the data
/// is missing and skips are gated, `Ok` otherwise.
fn gate_missing(found: bool, gated: bool, dat: &Dat) -> Result<(), String> {
    if found || !gated {
        return Ok(());
    }
    Err(format!(
        "{dat:?} is not installed (set AVENUE_GAMEDATA) and AVENUE_NO_SKIP is set: the test cannot run, and a skip would pass it"
    ))
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    /// Behaviour: missing game data is an error under the gate and a plain skip without it.
    /// Why: a gated run that skipped its real-data tests would report green with nothing run.
    #[test]
    fn missing_data_fails_only_under_the_gate() {
        let d = Dat::Game;
        assert!(gate_missing(false, true, &d).is_err());
        assert!(gate_missing(false, false, &d).is_ok());
        assert!(gate_missing(true, true, &d).is_ok());
    }
}

/// The locale archive's file name, matched without regard to case.
const LOCALE_FILE: &str = "SimCityLocale.dat";

/// Why [`Dat::english_locale`] found no English locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocaleError {
    /// The game data directory holds neither `English/SimCityLocale.dat` nor `SimCityLocale.dat`.
    Missing(PathBuf),
    /// The only locale is the root archive, and Steam installed it in another language.
    OtherLanguage { path: PathBuf, language: String },
}

impl std::fmt::Display for LocaleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocaleError::Missing(dir) => write!(
                f,
                "no English locale under {}: neither English/SimCityLocale.dat nor SimCityLocale.dat is there",
                dir.display()
            ),
            LocaleError::OtherLanguage { path, language } => write!(
                f,
                "{} is the {language} locale (the game's language in Steam); English is needed: set the game's language to English in Steam",
                path.display()
            ),
        }
    }
}

/// [`Dat::english_locale`] for the game data directory `dir`.
fn english_locale_in(dir: &std::path::Path) -> Result<PathBuf, LocaleError> {
    if let Some(f) = child_ignoring_case(dir, "English").and_then(|d| child_ignoring_case(&d, LOCALE_FILE)) {
        return Ok(f);
    }
    let Some(f) = child_ignoring_case(dir, LOCALE_FILE) else {
        return Err(LocaleError::Missing(dir.to_path_buf()));
    };
    match steam_language(dir) {
        Some(language) if !language.eq_ignore_ascii_case("english") => {
            Err(LocaleError::OtherLanguage { path: f, language })
        }
        _ => Ok(f),
    }
}

/// The entry `name` of `dir`, compared without regard to ASCII case (the exact name first).
fn child_ignoring_case(dir: &std::path::Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

/// The language Steam installed the game in: the `"language"` value of the app manifest
/// (`steamapps/appmanifest_<id>.acf`) whose `"installdir"` is the install's folder under
/// `steamapps/common`. `None` outside a Steam library or without such a manifest.
fn steam_language(install: &std::path::Path) -> Option<String> {
    let common = install.parent()?;
    let steamapps = common.parent()?;
    if !common.file_name()?.to_string_lossy().eq_ignore_ascii_case("common") {
        return None;
    }
    let folder = install.file_name()?.to_string_lossy().into_owned();
    let mut manifests: Vec<PathBuf> = std::fs::read_dir(steamapps)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                let n = n.to_string_lossy().to_ascii_lowercase();
                n.starts_with("appmanifest_") && n.ends_with(".acf")
            })
        })
        .collect();
    manifests.sort();
    manifests.into_iter().find_map(|p| {
        let text = std::fs::read_to_string(p).ok()?;
        let installdir = acf_value(&text, "installdir")?;
        if !installdir.eq_ignore_ascii_case(&folder) {
            return None;
        }
        acf_value(&text, "language")
    })
}

/// The value of the first `"key"  "value"` line of a Steam `.acf` text with this key.
fn acf_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut quoted = line.split('"').skip(1).step_by(2);
        if quoted.next()?.eq_ignore_ascii_case(key) { quoted.next().map(str::to_string) } else { None }
    })
}

/// A factory of a resource type for the World's `SL::spRM`: the record's key and bytes in, the COM
/// object out (what the type's PersistResourceFactory makes from the record).
pub type ResourceFactory = Rc<dyn Fn(&persist::ResourceKey, &[u8]) -> Option<Rc<dyn Object>>>;

/// A deferred registration of a service face on the context.
type FaceInit = Box<dyn FnOnce(&Ctx)>;

/// Builds a [`World`]: one method per SL slot, `.service`, `.classes`, `.bus`, `.resources`.
pub struct WorldBuilder {
    slots: Vec<Box<dyn FnOnce()>>,
    faces: Vec<FaceInit>,
    classes: Vec<Class>,
    bus: bool,
    dats: Vec<Dat>,
    empty_rm: bool,
    factories: HashMap<u32, ResourceFactory>,
    tick_services: Vec<av_base::ServiceRef>,
    class_slots: Vec<(u32, ClassSlot)>,
}

/// Puts the World's instance of a class into an SL slot (false: it does not answer the slot's
/// interface).
type ClassSlot = Box<dyn FnOnce(&Rc<dyn Object>) -> bool>;

macro_rules! class_slot_setters {
    ($($name:ident => $setter:ident: $ty:ty;)*) => {
        impl WorldBuilder {
            $(
                #[doc = concat!("The `", stringify!($setter), "` slot holds the World's instance of the class `clsid` (created by GZCOM from `.classes`, once per CLSID: [`World::instance`]), as `SL::OnCityInit` stores the city's components. Panics in `build` when the class does not answer the slot's interface.")]
                pub fn $name(mut self, clsid: u32) -> WorldBuilder {
                    self.class_slots.push((clsid, Box::new(|o: &Rc<dyn Object>| match framework::object::role::<$ty, _>(o) {
                        Some(v) => {
                            av_api::prelude::ctx().$setter(Some(v));
                            true
                        }
                        None => false,
                    })));
                    self
                }
            )*
        }
    };
}

class_slot_setters! {
    terrain_of => set_terrain: dyn av_api::TerrainInterface;
    terrain_map_of => set_terrain_map: dyn av_api::TerrainMapInterface;
    surface_water_of => set_surface_water: dyn av_api::SurfaceWaterInterface;
}

macro_rules! slot_setters {
    ($($name:ident => $setter:ident: $ty:ty;)*) => {
        impl WorldBuilder {
            $(
                #[doc = concat!("The `", stringify!($name), "` slot (`ctx().", stringify!($setter), "`) of the World's context.")]
                pub fn $name(mut self, v: Rc<$ty>) -> WorldBuilder {
                    self.slots.push(Box::new(move || av_api::prelude::ctx().$setter(Some(v))));
                    self
                }
            )*
        }
    };
}

slot_setters! {
    hour_clock_24 => set_clock_24_hour: dyn av_api::TwentyFourHourClockInterface;
    advisor_system => set_advisor_system: dyn av_api::AdvisorSystemInterface;
    aircraft_manager => set_aircraft_manager: dyn av_api::AutomataManagerInterface;
    airport_developer => set_airport_developer: dyn av_api::AirportDeveloperInterface;
    aura_sim => set_aura_sim: dyn av_api::AuraSimulatorInterface;
    budget_sim => set_budget_sim: dyn av_api::BudgetSimulatorInterface;
    building_development_sim => set_building_development_sim: dyn av_api::BuildingDevelopmentSimulatorInterface;
    city => set_city: dyn av_api::CityInterface;
    civic_building_sim => set_civic_building_sim: dyn av_api::CivicBuildingSimulatorInterface;
    commercial_sim => set_commercial_sim: dyn av_api::CommercialSimulatorInterface;
    crime_sim => set_crime_sim: dyn av_api::CrimeSimulatorInterface;
    demand_sim => set_demand_sim: dyn av_api::DemandSimulatorInterface;
    demolition => set_demolition: dyn av_api::DemolitionInterface;
    disaster_layer => set_disaster_layer: dyn av_api::DisasterLayerInterface;
    dispatch_manager => set_dispatch_manager: dyn av_api::DispatchManagerInterface;
    effects_manager => set_effects_manager: dyn av_api::EffectsManagerInterface;
    fire_protection_sim => set_fire_protection_sim: dyn av_api::FireProtectionSimulatorInterface;
    flammability_sim => set_flammability_sim: dyn av_api::FlammabilitySimulatorInterface;
    flora_sim => set_flora_sim: dyn av_api::FloraSimulatorInterface;
    history_warehouse => set_history_warehouse: dyn av_api::HistoryWarehouseInterface;
    industrial_sim => set_industrial_sim: dyn av_api::IndustrialSimulatorInterface;
    land_value_sim => set_land_value_sim: dyn av_api::LandValueSimulatorInterface;
    landfill_developer => set_landfill_developer: dyn av_api::LandfillDeveloperInterface;
    lot_configuration_manager => set_lot_configuration_manager: dyn av_api::LotConfigurationManagerInterface;
    lot_developer => set_lot_developer: dyn av_api::LotDeveloperInterface;
    lot_manager => set_lot_manager: dyn av_api::LotManager;
    neighbors_sim => set_neighbors_sim: dyn av_api::NeighborsSimulatorInterface;
    network_lot_manager => set_network_lot_manager: dyn av_api::NetworkLotManagerInterface;
    occupant_manager => set_occupant_manager: dyn av_api::OccupantManagerInterface;
    ordinance_sim => set_ordinance_sim: dyn av_api::OrdinanceSimulatorInterface;
    park_manager => set_park_manager: dyn av_api::ParkManagerInterface;
    pedestrian_manager => set_pedestrian_manager: dyn av_api::AutomataManagerInterface;
    plumbing_sim => set_plumbing_sim: dyn av_api::PlumbingSimulatorInterface;
    police_sim => set_police_sim: dyn av_api::PoliceSimulatorInterface;
    pollution_sim => set_pollution_sim: dyn av_api::PollutionSimulatorInterface;
    power_sim => set_power_sim: dyn av_api::PowerSimulatorInterface;
    prop_developer => set_prop_developer: dyn av_api::PropDeveloperInterface;
    prop_manager => set_prop_manager: dyn av_api::PropManagerInterface;
    residential_sim => set_residential_sim: dyn av_api::ResidentialSimulatorInterface;
    seaport_developer => set_seaport_developer: dyn av_api::SeaportDeveloperInterface;
    simulator => set_simulator: dyn av_api::SimulatorInterface;
    surface_water => set_surface_water: dyn av_api::SurfaceWaterInterface;
    terrain => set_terrain: dyn av_api::TerrainInterface;
    terrain_map => set_terrain_map: dyn av_api::TerrainMapInterface;
    tract_developer => set_tract_developer: dyn av_api::TractDeveloperInterface;
    traffic_network_map => set_traffic_network_map: dyn av_api::TrafficNetworkMapInterface;
    traffic_sim => set_traffic_sim: dyn av_api::TrafficSimulatorInterface;
    tutorial_system => set_tutorial_system: dyn av_api::TutorialSystemInterface;
    vehicle_manager => set_vehicle_manager: dyn av_api::AutomataManagerInterface;
    watercraft_manager => set_watercraft_manager: dyn av_api::AutomataManagerInterface;
    weather_sim => set_weather_sim: dyn av_api::WeatherSimulatorInterface;
    zone_developer => set_zone_developer: dyn av_api::ZoneDeveloperInterface;
    zone_manager => set_zone_manager: dyn av_api::ZoneManagerInterface;
    ccm => set_ccm: dyn av_api::sl::CheatCodeManagerInterface;
    view3d => set_view3d: dyn av_api::View3DWinInterface;
    command_server => set_command_server: dyn av_api::sl::CommandServerInterface;
    feature_manager => set_feature_manager: dyn av_api::FeatureManagerInterface;
    g_driver => set_g_driver: dyn av_api::GDriverInterface;
    gf => set_gf: dyn av_api::gz::GimexFactoryInterface;
    gs2 => set_gs2: dyn av_api::GraphicSystem2Interface;
    gs => set_gs: dyn av_api::sl::GraphicSystemInterface;
    glyph_texture_manager => set_glyph_texture_manager: dyn av_api::GlyphTextureManagerInterface;
    lua => set_lua: dyn av_api::LuaInterface;
    ms2 => set_ms2: dyn framework::message2::MessageServer2Interface;
    rdd => set_rdd: dyn av_api::sl::RealtimeDebugDisplay;
    rm => set_rm: dyn persist::iface::PersistResourceManagerInterface;
    render_properties => set_render_properties: dyn av_api::RenderPropertiesInterface;
    renderer => set_renderer: dyn av_api::Render3DInterface;
    sc4 => set_app: dyn av_api::ApplicationInterface;
    ss => set_ss: dyn av_api::sl::SndSysInterface;
    string_detokenizer => set_string_detokenizer: dyn av_api::StringDetokenizerInterface;
    texture_binding_factory => set_texture_binding_factory: dyn av_api::TextureBindingFactoryInterface;
    win_location_saver => set_win_location_saver: dyn av_api::ISLWinLocationSaver;
    view3d_win => set_view3d_win: dyn av_api::WinInterface;
    model_maker => set_model_maker: dyn av_api::ModelMakerInterface;
    view_utilities => set_view_utilities: dyn av_api::ViewUtilitiesInterface;
    win_app => set_win_sc4_app: dyn av_api::WinAppInterface;
    lighting_manager => set_lighting_manager: dyn av_api::LightingManagerInterface;
}

impl WorldBuilder {
    /// `GetSystemService(sid, I::IID)` answers `obj`: a service face of the World's context
    /// (`ctx().service`). A second call with the same pair replaces it.
    pub fn service<I: InterfaceId + ?Sized>(mut self, sid: u32, obj: Rc<I>) -> WorldBuilder {
        self.faces.push(Box::new(move |c: &Ctx| c.add_service_face::<I>(sid, obj)));
        self
    }

    /// The classes COM()->GetClassObject creates while the World lives (a domain crate's
    /// `CLASSES`), on the root director of the World's framework: the game's own lookups,
    /// `ctx().create` and [`World::create`] all see them. Several calls add up; a CLSID listed
    /// twice keeps its first entry, as `AddCls` does.
    pub fn classes(mut self, classes: &[Class]) -> WorldBuilder {
        self.classes.extend_from_slice(classes);
        self
    }

    /// The game's message server in `SL::spMS2`, in the service table and in the tick list,
    /// recording every message (see [`World::sent`]).
    pub fn bus(mut self) -> WorldBuilder {
        self.bus = true;
        self
    }

    /// The shipped `.dat` archives: `SL::spRM` of the World's context, and [`World::resource`].
    /// Panics when they are not installed: check [`Dat::installed`] first.
    pub fn resources(mut self, dat: Dat) -> WorldBuilder {
        self.dats.push(dat);
        self
    }

    /// An `SL::spRM` with no archive: every `GetResource` fails (`FindRecord` finds nothing), as for a
    /// key the shipped data lacks. For classes whose Init reads tunables the test does not need.
    pub fn no_resources(mut self) -> WorldBuilder {
        self.empty_rm = true;
        self
    }

    /// The factory `SL::spRM`'s `GetResource` uses for the records of `type_id` (what
    /// `RegisterObjectFactory` installs in the game: an exemplar, a binary resource...). A type
    /// without one fails `GetResource`, as `FindObjectFactory` finding none does.
    pub fn resource_factory(
        mut self,
        type_id: u32,
        f: impl Fn(&persist::ResourceKey, &[u8]) -> Option<Rc<dyn Object>> + 'static,
    ) -> WorldBuilder {
        self.factories.insert(type_id, Rc::new(f));
        self
    }

    /// The readers of the shipped records `SL::spRM` needs for the game's tunables: the binary
    /// exemplar (0x6534284a, as cISCResExemplar) and the FSH texture (0x7ab50e44, as
    /// ResTexture), see `dat.rs`. A `.resource_factory` of the same type replaces them.
    pub fn dat_readers(mut self) -> WorldBuilder {
        self.factories.entry(crate::dat::EXEMPLAR_TYPE).or_insert_with(|| Rc::new(crate::dat::exemplar));
        self.factories.entry(crate::dat::FSH_TYPE).or_insert_with(|| Rc::new(crate::dat::fsh_texture));
        self
    }

    /// One more service in the framework's tick list (after the bus, in call order).
    pub fn tick_service(mut self, service: av_base::ServiceRef) -> WorldBuilder {
        self.tick_services.push(service);
        self
    }

    pub fn build(self) -> World {
        let framework = Framework::new();
        // The World's own game context, current until it drops (docs/ARCHITECTURE-TARGET.md 2.5).
        let ctx: Rc<Ctx> = Rc::new(Ctx::new());
        let entered = services::enter(ctx.clone());
        // One registry of system services, linked the same way the game's application links its own.
        services::link_framework(&framework);
        for set in self.slots {
            set();
        }
        let bus = if self.bus {
            let server = RecordingServer::new();
            let face: Rc<dyn framework::message2::MessageServer2Interface> = server.clone();
            av_api::prelude::ctx().set_ms2(Some(face.clone()));
            ctx.add_service_face::<dyn framework::message2::MessageServer2Interface>(SID_MESSAGE_SERVER2, face);
            let svc: av_base::ServiceRef = Rc::new(BusService(server.clone()));
            // Init adds the message server's embedded tick member to the tick list.
            av_base::Service::init(&*svc);
            framework.add_to_tick(svc);
            Some(server)
        } else {
            None
        };
        for f in self.faces {
            f(&ctx);
        }
        for s in self.tick_services {
            framework.add_to_tick(s);
        }
        let mut resources = None;
        if self.empty_rm && self.dats.is_empty() {
            av_api::prelude::ctx()
                .set_rm(Some(sp_rm(Rc::new(persist::PersistResourceManager::new()), HashMap::default())));
        }
        if !self.dats.is_empty() {
            let mut rm = persist::PersistResourceManager::new();
            for d in &self.dats {
                let paths = d.paths();
                assert!(!paths.is_empty(), "{d:?} is not installed under {}", Dat::game_data().display());
                for p in paths {
                    rm.load_archive_from_path(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
                }
            }
            let rm = Rc::new(rm);
            av_api::prelude::ctx().set_rm(Some(sp_rm(rm.clone(), self.factories)));
            resources = Some(rm);
        }
        {
            let mut com = framework.com();
            // the factories as the crates list them: the director keeps the `Rc` of each object
            com.root_director_mut().add_classes(&self.classes);
        }
        let mut instances: HashMap<u32, Rc<dyn Object>> = HashMap::default();
        for (clsid, set) in self.class_slots {
            let o = instances
                .entry(clsid)
                .or_insert_with(|| {
                    ctx.create::<dyn Object>(clsid).unwrap_or_else(|| panic!("CLSID {clsid:#010x}: not in .classes"))
                })
                .clone();
            assert!(set(&o), "CLSID {clsid:#010x} does not answer the slot's interface");
        }
        // The slots the builder set are the test's inputs: the record starts after them.
        ctx.record_sets();
        World { framework, ctx, entered: Some(entered), bus, resources, ticks: 0, deliveries: Rc::default(), instances }
    }
}

/// `SL::spRM` over the World's archives: `GetResource` finds the record, makes the object with the factory of its type and asks it for the IID (the typed path).
/// Every other method of the manager is an `unreachable!` stub.
/// `OpenDBRecord` (read only) opens the record's bytes as a serial record, as INI files are read.
/// `GetAvailableResourceList` and `GetAvailableResourceListForType` list the archives' keys in TGI order. Unlike the original game, the listing is in TGI key order rather than each archive segment's record order, so a test that depends on segment order cannot use this
/// list.
fn sp_rm(
    rm: Rc<persist::PersistResourceManager>,
    factories: HashMap<u32, ResourceFactory>,
) -> Rc<dyn persist::iface::PersistResourceManagerInterface> {
    let rm2 = rm.clone();
    let rm3 = rm.clone();
    let typed: sl::FnGetResourceTyped = Box::new(move |key, _iid| {
        let f = factories.get(&key.type_id)?;
        let bytes = rm.get_resource(key).ok()?;
        f(key, &bytes)
    });
    Rc::new(sl::FnResourceManager {
        get_resource_typed: Some(typed),
        available_keys: Some(Box::new(move || rm2.keys().copied().collect())),
        open_db_record: Some(Box::new(move |key| {
            let bytes = rm3.get_resource(key).ok()?;
            Some(crate::dat::BytesRecord::new(*key, bytes) as Rc<dyn persist::iface::PersistDBRecord>)
        })),
        ..Default::default()
    })
}

/// One isolated game context. Dropping it leaves its context (every slot and service it held
/// goes) and gives the thread its previous one back.
pub struct World {
    framework: Rc<Framework>,
    ctx: Rc<Ctx>,
    entered: Option<av_core::Entered<av_api::services::Services>>,
    bus: Option<Rc<RecordingServer>>,
    resources: Option<Rc<persist::PersistResourceManager>>,
    ticks: u32,
    /// What the probes got, in order (`World::deliveries`).
    deliveries: Rc<std::cell::RefCell<Vec<(&'static str, u32)>>>,
    /// The instances the `*_of(clsid)` slot setters created, by CLSID.
    instances: HashMap<u32, Rc<dyn Object>>,
}

impl World {
    pub fn builder() -> WorldBuilder {
        WorldBuilder {
            slots: Vec::new(),
            faces: Vec::new(),
            classes: Vec::new(),
            bus: false,
            dats: Vec::new(),
            empty_rm: false,
            factories: HashMap::default(),
            tick_services: Vec::new(),
            class_slots: Vec::new(),
        }
    }

    /// The World's instance of `clsid` (the one the `*_of(clsid)` slot setters stored), asked
    /// for `I`.
    pub fn instance<I: InterfaceId + ?Sized>(&self, clsid: u32) -> Option<Rc<I>> {
        framework::object::role::<I, _>(self.instances.get(&clsid)?)
    }

    /// Creates the class with the given CLSID and asks it for `I`; on a miss the object is dropped and the answer is None. None for an unknown CLSID.
    pub fn create<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self, clsid: u32) -> Option<Rc<I>> {
        self.ctx.create::<I>(clsid)
    }

    /// Adds the COM service `obj` under the service ID `sid` at `priority`, as a system service base. Returns false when the ID is already taken.
    pub fn add_system_service(&self, sid: u32, priority: i32, obj: Rc<dyn Object>) -> bool {
        let svc: av_base::ServiceRef =
            Rc::new(std::cell::RefCell::new(framework::system_service::SystemService::new(sid, priority)));
        self.ctx.add_system_service(&self.framework, svc, obj)
    }

    /// Removes the service registered under `sid`. Returns true outside shutdown, including for an ID it does not hold.
    pub fn remove_system_service(&self, sid: u32) -> bool {
        match self.framework.get_system_service(sid) {
            Some(svc) => self.framework.remove_system_service(&svc),
            None => true,
        }
    }

    /// `GetFramework()->GetSystemService(sid, I::IID, &p)` as the game asks it (`ctx().service`).
    pub fn service<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self, sid: u32) -> Option<Rc<I>> {
        self.ctx.service::<I>(sid)
    }

    /// The registered service IDs, highest priority first; among equal priorities, the latest first.
    pub fn system_services(&self) -> Vec<u32> {
        self.framework.services_descending().iter().map(|s| s.service_id()).collect()
    }

    /// `obj` as the interface `I` ([`framework::object::role`]).
    pub fn role<I: InterfaceId + ?Sized, T: Object + ?Sized>(&self, obj: &Rc<T>) -> Option<Rc<I>> {
        framework::object::role::<I, _>(obj)
    }

    fn server(&self) -> &Rc<RecordingServer> {
        self.bus.as_ref().expect("the World has no bus: build it with .bus()")
    }

    /// MessageSend(msg) of a new StandardMessage of type `id`; the server's answer.
    // Public test API used across crates: it keeps taking the payload by value.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "message builders are passed by value at many call sites and as fn values"
    )]
    pub fn send(&self, id: u32, payload: Msg) -> bool {
        use framework::message2::MessageServer2Interface;
        self.server().message_send(&payload.build(id))
    }

    /// MessagePost(msg, false): delivered on the next [`World::tick`].
    // Public test API used across crates: it keeps taking the payload by value.
    #[allow(
        clippy::needless_pass_by_value,
        reason = "message builders are passed by value at many call sites and as fn values"
    )]
    pub fn post(&self, id: u32, payload: Msg) -> bool {
        use framework::message2::MessageServer2Interface;
        self.server().message_post(&payload.build(id), false)
    }

    /// Every message sent or posted through the bus so far (the test's own included), in order.
    pub fn sent(&self) -> Vec<Sent> {
        self.server().sent.borrow().clone()
    }

    /// Forgets the recorded messages.
    pub fn clear_sent(&self) {
        self.server().sent.borrow_mut().clear();
    }

    /// The message types `obj` is subscribed to on the bus (`AddNotification`), ascending. `obj` is
    /// the object itself or its MessageTarget2Interface face.
    pub fn subscriptions<T: ?Sized>(&self, obj: &Rc<T>) -> Vec<u32> {
        self.server().subscriptions_of(Rc::as_ptr(obj).cast::<()>())
    }

    /// The bus as the game reaches it (`ctx().ms2()`, `SL::spMS2)`: the raw calls of
    /// MessageServer2Interface and the typed ones of `api::MessageServer2Ext`. What goes through it is
    /// recorded in [`World::sent`].
    pub fn ms2(&self) -> Rc<dyn framework::message2::MessageServer2Interface> {
        self.server().clone()
    }

    /// A new message target that records what it gets in [`World::deliveries`] under `tag`.
    pub fn probe(&self, tag: &'static str) -> Rc<Probe> {
        Probe::new(tag, self.deliveries.clone())
    }

    /// `(tag, type)` of every message the probes got, in delivery order.
    pub fn deliveries(&self) -> Vec<(&'static str, u32)> {
        self.deliveries.borrow().clone()
    }

    /// Forgets the deliveries.
    pub fn clear_deliveries(&self) {
        self.deliveries.borrow_mut().clear();
    }

    /// The record of `(type, group, instance)` in the loaded `.dat` archives (decompressed).
    pub fn resource(&self, type_id: u32, group_id: u32, instance_id: u32) -> Option<Vec<u8>> {
        let rm = self.resources.as_deref().expect("the World has no resources: build it with .resources(..)");
        rm.get_resource(&persist::ResourceKey { type_id, group_id, instance_id }).ok()
    }

    /// Looks up the record for the key, makes it with its type's factory (`resource_factory`, `dat_readers`) and asks it for `I`.
    pub fn get_resource<I: InterfaceId + ?Sized>(
        &self,
        type_id: u32,
        group_id: u32,
        instance_id: u32,
    ) -> Option<Rc<I>> {
        sl::get_resource::<I>(&persist::ResourceKey { type_id, group_id, instance_id })
    }

    /// Every `(group, instance)` of a type in the loaded archives, in key order.
    pub fn resource_keys(&self, type_id: u32) -> Vec<(u32, u32)> {
        let rm = self.resources.as_deref().expect("the World has no resources: build it with .resources(..)");
        rm.keys_by_type(type_id).map(|k| (k.group_id, k.instance_id)).collect()
    }

    /// Every write of an SL slot since [`WorldBuilder::build`], in order: the SL global
    /// (`"spLotManager"`), the `SL::On`* function that wrote it (`None` for any other writer) and
    /// whether an object was stored.
    pub fn slot_sets(&self) -> Vec<av_api::services::SlotSet> {
        self.ctx.slot_sets()
    }

    /// `n` framework ticks: each one is `OnTick(count)` over the tick list, the count going up
    /// by one per tick (what the run loop's `OnIdle` passes).
    pub fn tick(&mut self, n: u32) {
        for _ in 0..n {
            self.framework.on_tick(self.ticks);
            self.ticks = self.ticks.wrapping_add(1);
        }
    }

    /// One idle pass: advances the framework's tick counter, and every `onIdleInterval` (4) ticks runs the idle list.
    pub fn idle(&self) {
        self.framework.on_idle();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.ctx.stop_recording();
        // The scopes go view, city, app while the World's context is still current (the objects
        // that die then read it), then the thread gets its previous context back.
        self.ctx.leave_all();
        drop(self.entered.take());
    }
}

/// The English locale lookup over the install layouts the game runs from.
#[cfg(test)]
mod locale_tests {
    use super::*;
    use std::path::Path;

    /// A fresh `steamapps/common/SimCity 4 Deluxe` tree under the temp directory, per test.
    fn steam_install(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("av-testkit-locale-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install = root.join("steamapps").join("common").join("SimCity 4 Deluxe");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(install.join("SimCity_1.dat"), b"").unwrap();
        install
    }

    fn manifest(install: &Path, installdir: &str, language: &str) {
        let text = format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"1\"\n\t\"installdir\"\t\t\"{installdir}\"\n\t\"UserConfig\"\n\t{{\n\t\t\"language\"\t\t\"{language}\"\n\t}}\n}}\n"
        );
        std::fs::write(install.parent().unwrap().parent().unwrap().join("appmanifest_1.acf"), text).unwrap();
    }

    /// Behaviour: the Mac and retail layouts give the archive of the English folder.
    /// Why: the game loads the language directory's `*.dat` after the data directory's.
    #[test]
    fn the_english_folder_holds_the_locale() {
        let install = steam_install("folder");
        std::fs::create_dir_all(install.join("English")).unwrap();
        std::fs::write(install.join("English").join("SimCityLocale.dat"), b"").unwrap();
        assert_eq!(english_locale_in(&install), Ok(install.join("English").join("SimCityLocale.dat")));
    }

    /// Behaviour: the Steam Windows layout gives the root `SimCityLocale.DAT`, whatever the case of its name.
    /// Why: that install has no language folders; the game loads every `*.dat` of the data directory, matching
    /// names without regard to case.
    #[test]
    fn the_steam_root_locale_is_found_without_regard_to_case() {
        let install = steam_install("root");
        std::fs::write(install.join("SimCityLocale.DAT"), b"").unwrap();
        manifest(&install, "SimCity 4 Deluxe", "english");
        let found = english_locale_in(&install).unwrap();
        assert!(found.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case("SimCityLocale.dat"));
        assert!(found.is_file());
    }

    /// Behaviour: a root locale installed in another language is refused, naming the language.
    /// Why: Steam replaces the root archive with the chosen language's, and the save tests compare English texts.
    #[test]
    fn a_root_locale_in_another_language_is_not_english() {
        let install = steam_install("other");
        std::fs::write(install.join("SimCityLocale.DAT"), b"").unwrap();
        manifest(&install, "SimCity 4 Deluxe", "brazilian");
        match english_locale_in(&install) {
            Err(LocaleError::OtherLanguage { language, .. }) => assert_eq!(language, "brazilian"),
            other => panic!("expected another language, got {other:?}"),
        }
    }

    /// Behaviour: the manifest of another game in the same library does not decide the language.
    /// Why: only the manifest whose install folder is this one describes the installed locale.
    #[test]
    fn another_games_manifest_is_ignored() {
        let install = steam_install("foreign");
        std::fs::write(install.join("SimCityLocale.DAT"), b"").unwrap();
        manifest(&install, "Some Other Game", "german");
        assert!(english_locale_in(&install).is_ok());
    }

    /// Behaviour: an install without any locale archive reports the directory.
    /// Why: the tests that need the texts fail with a message that says where they looked.
    #[test]
    fn a_missing_locale_names_the_directory() {
        let install = steam_install("missing");
        assert_eq!(english_locale_in(&install), Err(LocaleError::Missing(install.clone())));
    }
}
