//! City object implementing the city, message-target, serializable and property-holder interfaces.
//! Its components are `RefCell<Option<Rc<dyn ...>>>` slots, where `None` means no component.
//! The `Rc` is the object: `AddRef`/`Release` maintain the reference count, the last release runs shutdown, and dropping the last `Rc` frees the city.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::{LoadError, read_i32_checked, read_u32_checked};
use ::av_lib::property::PropertyHolder;
use av_iface::*;
use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};
use framework::refcount::RefCount;

/// Interface IDs answered by this city object.
pub const IID_CITY_8990C372: u32 = 0x8990c372;
/// Message-target interface, served by the message-target sub-object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Serializable interface, served by the serializable sub-object.
pub const IID_IGZ_SERIALIZABLE_CITY: u32 = 0xe4fda3d4;

/// Message type `179934080` (0x0ab99380) announcing a city name change.
pub const MSG_CITY_NAME_CHANGED: u32 = 179934080;
/// Message type `179934081` (0x0ab99381) announcing a mayor name change.
pub const MSG_MAYOR_NAME_CHANGED: u32 = 179934081;
/// The established message value is computed as `651370181 - established`.
pub const MSG_CITY_ESTABLISHED_BASE: u32 = 651370181;
/// Shutdown unregisters these cheat codes from the cheat code manager.
pub const SHUTDOWN_CHEATS: [u32; 2] = [0xea73fcc2, 0xea73fcd8];
/// Shutdown removes this city's message-server notifications for each listed message type, in order.
pub const SHUTDOWN_NOTIFICATIONS: [u32; 8] = [
    650523459,
    <msg::Msgcbac4b3f as MessageId>::ID,
    1806453568,
    <msg::Msgebac4b41 as MessageId>::ID,
    <msg::Msgebac4b42 as MessageId>::ID,
    <msg::Msgabac4a22 as MessageId>::ID,
    <msg::Msg8bb5eae9 as MessageId>::ID,
    <msg::Msgabb5eaeb as MessageId>::ID,
];
/// Shutdown unregisters these commands from the command server, in order.
pub const SHUTDOWN_COMMANDS: [u32; 7] =
    [0xcbac4b3f, 1806453568, 0xebac4b41, 0xebac4b42, 0xabac4a22, 0x8bb5eae9, 0xabb5eaeb];

/// Node of the city's retained-records list, handled by the retained-record read and write paths.
pub struct RetainedRecordData {
    pub key: PersistResourceKey,
    pub data: Vec<u8>,
}

type Slot<T> = RefCell<Option<Rc<T>>>;

/// Plain-data core of [`City`]: every scalar, name and retained record, with no interior mutability.
pub struct City2State {
    /// Set by Init and cleared by Shutdown.
    pub initialized: u8,
    /// Whether the city has been set up.
    pub established: u8,
    /// Difficulty level, a 4-byte integer read and written through its getter and setter.
    pub difficulty_level: i32,
    /// Set by Read and Init.
    pub read_flag_4c: u8,
    /// Set when the city name has changed.
    pub city_name_changed: u8,
    /// A 32-bit number identifying this city.
    pub city_serial_number: u32,
    /// A 32-bit number identifying a new occupant.
    pub new_occupant_serial_number: u32,
    /// The original language and country, and the last language and country.
    pub original_language: i32,
    pub original_country: i32,
    pub last_language: i32,
    pub last_country: i32,
    /// The date the city came into being.
    pub birth_date: u32,
    /// Where the city's save file is kept.
    pub save_file_path: EngineString,
    /// Read and written with the city (R-O0-13c).
    pub rz_string_98: EngineString,
    /// The city name, and the name before the first `SetCityName`.
    pub city_name: EngineString,
    pub original_city_name: EngineString,
    /// The mayor name, and the first one.
    pub mayor_name: EngineString,
    pub original_mayor_name: EngineString,
    /// The city description, and the first one.
    pub city_description: EngineString,
    pub original_city_description: EngineString,
    /// The world position (longitude, latitude) and base elevation.
    pub world_longitude: f32,
    pub world_latitude: f32,
    pub world_base_elevation: f32,
    /// The save disable count, and the UI lock count.
    pub save_disable_count: i32,
    pub ui_lock_count: i32,
    /// Size in meters, cell width, and 1/cell width, each as a pair.
    pub size_x: f32,
    pub size_z: f32,
    pub cell_width_x: f32,
    pub cell_width_z: f32,
    pub inv_cell_width_x: f32,
    pub inv_cell_width_z: f32,
    /// Cell counts.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    /// Set to 1 in the constructor to write the region view thumbnail.
    pub write_region_thumbnail: u8,
    /// A list of `RetainedRecordData`.
    pub retained_records: Vec<RetainedRecordData>,
}

impl City2State {
    /// The state of a freshly constructed city with the given serial number and locale.
    pub fn new(serial: u32, language: i32, country: i32) -> Self {
        Self {
            initialized: 0,
            established: 0,
            difficulty_level: 0,
            read_flag_4c: 0,
            city_name_changed: 0,
            city_serial_number: serial,
            new_occupant_serial_number: 0,
            original_language: language,
            original_country: country,
            last_language: language,
            last_country: country,
            birth_date: 0,
            save_file_path: EngineString::new(),
            rz_string_98: EngineString::new(),
            city_name: EngineString::new(),
            original_city_name: EngineString::new(),
            mayor_name: EngineString::new(),
            original_mayor_name: EngineString::new(),
            city_description: EngineString::new(),
            original_city_description: EngineString::new(),
            // Float fields are initialised from raw bit patterns: 1123294904 (the world longitude), 1108845527 and 1110966272.
            world_longitude: f32::from_bits(1123294904),
            world_latitude: f32::from_bits(1108845527),
            world_base_elevation: f32::from_bits(1110966272),
            save_disable_count: 0,
            ui_lock_count: 0,
            size_x: 0.0,
            size_z: 0.0,
            cell_width_x: 16.0,
            cell_width_z: 16.0,
            inv_cell_width_x: 0.0625,
            inv_cell_width_z: 0.0625,
            cell_count_x: 0,
            cell_count_z: 0,
            write_region_thumbnail: 1,
            retained_records: Vec::new(),
        }
    }
}

impl City2State {
    /// Writes the scalar fields and the six names in stream order (everything between the property holder and the components).
    pub fn write_header(&self, s: &dyn OStream) {
        s.set_uint32(self.city_serial_number);
        s.set_uint32(self.new_occupant_serial_number);
        s.set_sint32(self.original_language);
        s.set_sint32(self.original_country);
        s.set_sint32(self.last_language);
        s.set_sint32(self.last_country);
        s.set_uint32(self.birth_date);
        s.set_uint8(self.established);
        s.set_uint8(self.difficulty_level.trunc::<u8>());
        s.set_gz_str(&self.city_name);
        s.set_gz_str(&self.original_city_name);
        s.set_gz_str(&self.mayor_name);
        s.set_gz_str(&self.original_mayor_name);
        s.set_gz_str(&self.city_description);
        s.set_gz_str(&self.original_city_description);
        s.set_float32(self.world_longitude);
        s.set_float32(self.world_latitude);
        s.set_float32(self.world_base_elevation);
        s.set_uint32(self.save_disable_count.cast_unsigned());
        s.set_float32(self.size_x);
        s.set_float32(self.size_z);
        s.set_float32(self.cell_width_x);
        s.set_float32(self.cell_width_z);
        s.set_float32(self.inv_cell_width_x);
        s.set_float32(self.inv_cell_width_z);
        s.set_sint32(self.cell_count_x);
        s.set_sint32(self.cell_count_z);
    }

    /// Reads what [`City2State::write_header`] wrote. Versions below 10 have no difficulty byte, so it is derived
    /// from the established flag (2 if established, otherwise 0). A stream failure on any field is a [`LoadError`].
    pub fn read_header_checked(&mut self, s: &dyn IStream, ver: u16) -> Result<(), LoadError> {
        fn f32_of(s: &dyn IStream) -> Result<f32, LoadError> {
            let mut v = 0.0f32;
            if s.get_float32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
        }
        fn u8_of(s: &dyn IStream) -> Result<u8, LoadError> {
            let mut v = 0u8;
            if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
        }
        fn str_of(s: &dyn IStream, out: &mut EngineString) -> Result<(), LoadError> {
            if s.get_gz_str(out) { Ok(()) } else { Err(LoadError::StreamError) }
        }
        self.city_serial_number = read_u32_checked(s)?;
        self.new_occupant_serial_number = read_u32_checked(s)?;
        self.original_language = read_i32_checked(s)?;
        self.original_country = read_i32_checked(s)?;
        self.last_language = read_i32_checked(s)?;
        self.last_country = read_i32_checked(s)?;
        self.birth_date = read_u32_checked(s)?;
        self.established = u8_of(s)?;
        self.difficulty_level = if ver >= 10 {
            i32::from(u8_of(s)?)
        } else if self.established != 0 {
            2
        } else {
            0
        };
        str_of(s, &mut self.city_name)?;
        str_of(s, &mut self.original_city_name)?;
        str_of(s, &mut self.mayor_name)?;
        str_of(s, &mut self.original_mayor_name)?;
        str_of(s, &mut self.city_description)?;
        str_of(s, &mut self.original_city_description)?;
        self.world_longitude = f32_of(s)?;
        self.world_latitude = f32_of(s)?;
        self.world_base_elevation = f32_of(s)?;
        // This field is read as an unsigned 32-bit value, not a signed one.
        self.save_disable_count = read_u32_checked(s)?.cast_signed();
        self.size_x = f32_of(s)?;
        self.size_z = f32_of(s)?;
        self.cell_width_x = f32_of(s)?;
        self.cell_width_z = f32_of(s)?;
        self.inv_cell_width_x = f32_of(s)?;
        self.inv_cell_width_z = f32_of(s)?;
        self.cell_count_x = read_i32_checked(s)?;
        self.cell_count_z = read_i32_checked(s)?;
        Ok(())
    }
}

/// City (sizeof 0x3d0).
pub struct City {
    pub me: Weak<City>,
    /// A property holder with its own counter and a list of properties.
    /// In its own `Rc` so the interface lookup can hand out the property holder interface
    /// (0x25216283).
    pub property_holder: Rc<PropertyHolder>,
    /// The reference count.
    pub ref_count: RefCount,
    /// Plain-data scalar and string state, kept behind one short-lived borrow.
    pub st: RefCell<City2State>,
    pub demolition_utility: Slot<dyn DemolitionInterface>,
    pub dispatch_manager: Slot<dyn DispatchManagerInterface>,
    pub history_warehouse: Slot<dyn HistoryWarehouseInterface>,
    pub occupant_manager: Slot<dyn OccupantManagerInterface>,
    pub prop_manager: Slot<dyn PropManagerInterface>,
    pub zone_manager: Slot<dyn ZoneManagerInterface>,
    pub zone_developer: Slot<dyn ZoneDeveloperInterface>,
    pub lot_developer: Slot<dyn LotDeveloperInterface>,
    pub tract_developer: Slot<dyn TractDeveloperInterface>,
    pub lot_manager: Slot<dyn LotManager>,
    pub lot_configuration_manager: Slot<dyn LotConfigurationManagerInterface>,
    pub prop_developer: Slot<dyn PropDeveloperInterface>,
    pub network_lot_manager: Slot<dyn NetworkLotManagerInterface>,
    /// Interface ID 0x6ad4b9f1, filled when the city components are created.
    pub city_detail_manager: Slot<dyn CityDetailManagerInterface>,
    pub simulator: Slot<dyn SimulatorInterface>,
    pub aura_simulator: Slot<dyn AuraSimulatorInterface>,
    pub budget_simulator: Slot<dyn BudgetSimulatorInterface>,
    pub building_development_simulator: Slot<dyn BuildingDevelopmentSimulatorInterface>,
    pub commercial_simulator: Slot<dyn CommercialSimulatorInterface>,
    pub crime_simulator: Slot<dyn CrimeSimulatorInterface>,
    pub demand_simulator: Slot<dyn DemandSimulatorInterface>,
    pub fire_protection_simulator: Slot<dyn FireProtectionSimulatorInterface>,
    pub flammability_simulator: Slot<dyn FlammabilitySimulatorInterface>,
    pub flora_simulator: Slot<dyn FloraSimulatorInterface>,
    pub industrial_simulator: Slot<dyn IndustrialSimulatorInterface>,
    pub land_value_simulator: Slot<dyn LandValueSimulatorInterface>,
    pub neighbors_simulator: Slot<dyn NeighborsSimulatorInterface>,
    pub ordinance_simulator: Slot<dyn OrdinanceSimulatorInterface>,
    pub plumbing_simulator: Slot<dyn PlumbingSimulatorInterface>,
    pub police_simulator: Slot<dyn PoliceSimulatorInterface>,
    pub pollution_simulator: Slot<dyn PollutionSimulatorInterface>,
    pub power_simulator: Slot<dyn PowerSimulatorInterface>,
    pub residential_simulator: Slot<dyn ResidentialSimulatorInterface>,
    pub traffic_simulator: Slot<dyn TrafficSimulatorInterface>,
    pub weather_simulator: Slot<dyn WeatherSimulatorInterface>,
    pub my_sim_agent_simulator: Slot<dyn MySimAgentSimulatorInterface>,
    pub civic_building_simulator: Slot<dyn CivicBuildingSimulatorInterface>,
    pub landfill_developer: Slot<dyn LandfillDeveloperInterface>,
    pub airport_developer: Slot<dyn AirportDeveloperInterface>,
    pub seaport_developer: Slot<dyn SeaportDeveloperInterface>,
    pub park_manager: Slot<dyn ParkManagerInterface>,
    pub disaster_layer: Slot<dyn DisasterLayerInterface>,
    pub advisor_system: Slot<dyn AdvisorSystemInterface>,
    pub tutorial_system: Slot<dyn TutorialSystemInterface>,
    pub vehicle_manager: Slot<dyn AutomataManagerInterface>,
    pub pedestrian_manager: Slot<dyn AutomataManagerInterface>,
    pub aircraft_manager: Slot<dyn AutomataManagerInterface>,
    pub watercraft_manager: Slot<dyn AutomataManagerInterface>,
    pub automata_controller_manager: Slot<dyn AutomataControllerManagerInterface>,
    pub automata_script_system: Slot<dyn AutomataScriptSystemInterface>,
    pub traffic_network: Slot<dyn TrafficNetworkMapInterface>,
    pub city_situation_manager: Slot<dyn CitySituationManagerInterface>,
    pub surface_water: Slot<dyn SurfaceWaterInterface>,
    pub terrain: Slot<dyn TerrainInterface>,
    pub clock24: Slot<dyn TwentyFourHourClockInterface>,
    pub effects_manager: Slot<dyn EffectsManagerInterface>,
    pub network_manager: Slot<dyn NetworkManagerInterface>,
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si;

/// `LM()`: GetSystemService(1142837360, 5552085), the face avenue registers for it. `at` names
/// the caller and slot in the panic (the original does not check and crashes on null).
fn language_manager(at: &str) -> Rc<RefCell<framework::language::LanguageManager>> {
    av_iface::prelude::ctx()
        .try_language_manager()
        .unwrap_or_else(|| panic!("{at}: RZ::LM() null (the original does not check)"))
}

/// The constructor stores the current language and country from the locale manager, reading each through its own call.
fn lm_language_and_country() -> (i32, i32) {
    let lang = language_manager(" GetCurrentLanguage (+0x38)").borrow().get_current_language().cast_signed();
    let country = language_manager(" GetCurrentCountry (+0xd8)").borrow().get_current_country().cast_signed();
    (lang, country)
}

/// `SL::spMS2` as the message server face (the slot is `Rc<dyn Any>`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Shutdown removes the cheat-code notification, then unregisters each cheat code in [`SHUTDOWN_CHEATS`] in order, ignoring the results.
fn ccm_shutdown(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, target: Option<&TargetRef>) {
    if let Some(target) = target {
        ccm.remove_notification2(target, 0);
    }
    for id in SHUTDOWN_CHEATS {
        ccm.unregister_cheat_code(id);
    }
}

/// Shutdown's `spCommandServer->UnregisterCommand(id)`, result ignored.
/// The command server is an `Rc<dyn Any>` holding an `Rc<dyn CommandServerReg>` (the av_lib
/// convention).
fn command_server_unregister(cs: &dyn av_iface::sl::CommandServerInterface, id: u32) {
    cs.unregister_command(id);
}

/// Calls `run_message_server2_pump(100, 500, 5000)` on the game app, holding a clone of its
/// reference.
fn pump() {
    if let Some(app) = ctx().try_sc4() {
        app.run_message_server2_pump(100, 500, 5000);
    }
}

/// Cuts the `EngineString` at `n` bytes.
/// Unlike the original game, `EngineString` holds a Rust String, so a cut inside a UTF-8
/// sequence backs off to the last whole character.
fn cut_bytes(s: &mut EngineString, n: usize) {
    let t = s.as_str();
    if t.len() > n {
        let mut k = n;
        while !t.is_char_boundary(k) {
            k -= 1;
        }
        s.resize(k);
    }
}

impl City {
    /// Default constructor. Reads the language and country through [`lm_language_and_country`] and passes them to [`City::new_with`].
    pub fn new() -> Rc<Self> {
        let (lang, country) = lm_language_and_country();
        Self::new_with(::av_lib::load_save_help_extra::create_city_serial_number(), lang, country)
    }

    /// Constructs the city with the given serial number and locale language and country, and finishes by firing the city-created notification.
    pub fn new_with(serial: u32, language: i32, country: i32) -> Rc<Self> {
        let c = Rc::new_cyclic(|me| City {
            me: me.clone(),
            property_holder: PropertyHolder::new().into_rc(),
            ref_count: RefCount::new(0),
            st: RefCell::new(City2State::new(serial, language, country)),
            demolition_utility: RefCell::new(None),
            dispatch_manager: RefCell::new(None),
            history_warehouse: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            prop_manager: RefCell::new(None),
            zone_manager: RefCell::new(None),
            zone_developer: RefCell::new(None),
            lot_developer: RefCell::new(None),
            tract_developer: RefCell::new(None),
            lot_manager: RefCell::new(None),
            lot_configuration_manager: RefCell::new(None),
            prop_developer: RefCell::new(None),
            network_lot_manager: RefCell::new(None),
            city_detail_manager: RefCell::new(None),
            simulator: RefCell::new(None),
            aura_simulator: RefCell::new(None),
            budget_simulator: RefCell::new(None),
            building_development_simulator: RefCell::new(None),
            commercial_simulator: RefCell::new(None),
            crime_simulator: RefCell::new(None),
            demand_simulator: RefCell::new(None),
            fire_protection_simulator: RefCell::new(None),
            flammability_simulator: RefCell::new(None),
            flora_simulator: RefCell::new(None),
            industrial_simulator: RefCell::new(None),
            land_value_simulator: RefCell::new(None),
            neighbors_simulator: RefCell::new(None),
            ordinance_simulator: RefCell::new(None),
            plumbing_simulator: RefCell::new(None),
            police_simulator: RefCell::new(None),
            pollution_simulator: RefCell::new(None),
            power_simulator: RefCell::new(None),
            residential_simulator: RefCell::new(None),
            traffic_simulator: RefCell::new(None),
            weather_simulator: RefCell::new(None),
            my_sim_agent_simulator: RefCell::new(None),
            civic_building_simulator: RefCell::new(None),
            landfill_developer: RefCell::new(None),
            airport_developer: RefCell::new(None),
            seaport_developer: RefCell::new(None),
            park_manager: RefCell::new(None),
            disaster_layer: RefCell::new(None),
            advisor_system: RefCell::new(None),
            tutorial_system: RefCell::new(None),
            vehicle_manager: RefCell::new(None),
            pedestrian_manager: RefCell::new(None),
            aircraft_manager: RefCell::new(None),
            watercraft_manager: RefCell::new(None),
            automata_controller_manager: RefCell::new(None),
            automata_script_system: RefCell::new(None),
            traffic_network: RefCell::new(None),
            city_situation_manager: RefCell::new(None),
            surface_water: RefCell::new(None),
            terrain: RefCell::new(None),
            clock24: RefCell::new(None),
            effects_manager: RefCell::new(None),
            network_manager: RefCell::new(None),
        });
        ::av_lib::sl_accessor::on_city_create(Some(c.clone() as Rc<dyn CityInterface>));
        c
    }

    fn rc(&self) -> Rc<City> {
        self.me.upgrade().expect("cSC4City outside its Rc")
    }

    /// `this` as the message's void1 (the address the original stores).
    fn addr(&self) -> u64 {
        std::ptr::from_ref::<City>(self) as u64
    }

    /// The message target interface of this object.
    pub fn as_target(&self) -> TargetRef {
        self.rc() as TargetRef
    }

    /// The standard message used by `SetCityName`, `SetMayorName`, and `SetEstablished`:
    /// its type is set, then this object is set as its void and unknown pointers.
    fn city_message(&self, t: u32) -> MessageRef {
        let msg = StandardMessage::new();
        msg.set_type(t);
        msg.set_data(1, self.addr());
        msg.set_unknown(
            self.me
                .upgrade()
                .map(|c| framework::concrete_slot::published::<dyn av_iface::CityInterface>(c) as Rc<dyn Object>),
        );
        msg
    }

    /// Does nothing unless the city is initialised. Otherwise it fires the city-shutdown notification, then shuts down and releases each component, clearing its slot; the slot stays set while its own shutdown runs.
    /// Between the occupant manager's shutdown and release, the message server is pumped to process pending messages.
    /// Then the cheat code manager, the 8 message-server notifications and the 7 commands are cleaned up, followed by one more pump. The city is marked uninitialised and the function returns true.
    pub fn shutdown_impl(&self) -> bool {
        if self.st.borrow().initialized == 0 {
            return true;
        }
        ::av_lib::sl_accessor::on_city_shutdown();
        macro_rules! down {
            ($($f:ident),*) => {$(
                let c = self.$f.borrow().clone();
                if let Some(c) = c {
                    c.shutdown();
                    *self.$f.borrow_mut() = None;
                    drop(c);
                }
            )*};
        }
        down!(
            tutorial_system,
            city_situation_manager,
            advisor_system,
            watercraft_manager,
            aircraft_manager,
            pedestrian_manager,
            vehicle_manager,
            traffic_network,
            automata_controller_manager,
            automata_script_system,
            demolition_utility,
            disaster_layer,
            civic_building_simulator,
            my_sim_agent_simulator,
            weather_simulator,
            traffic_simulator,
            residential_simulator,
            power_simulator,
            pollution_simulator,
            police_simulator,
            plumbing_simulator,
            ordinance_simulator,
            neighbors_simulator,
            land_value_simulator,
            industrial_simulator,
            flora_simulator,
            flammability_simulator,
            fire_protection_simulator,
            crime_simulator,
            commercial_simulator,
            budget_simulator,
            aura_simulator,
            demand_simulator,
            airport_developer,
            seaport_developer,
            park_manager,
            landfill_developer,
            zone_developer,
            lot_developer,
            tract_developer,
            building_development_simulator,
            dispatch_manager,
            network_manager,
            clock24,
            prop_developer,
            network_lot_manager,
            city_detail_manager,
            lot_configuration_manager,
            lot_manager,
            zone_manager
        );
        let om = self.occupant_manager.borrow().clone();
        if let Some(om) = om {
            om.shutdown();
            pump();
            *self.occupant_manager.borrow_mut() = None;
            drop(om);
        }
        down!(prop_manager, effects_manager, surface_water, terrain, history_warehouse, simulator);
        // While the city is being dropped its `Rc` is already gone: the notification removals,
        // which need the city as a target, are skipped then.
        let target = self.me.upgrade().map(|t| t as TargetRef);
        if let Some(ccm) = ctx().try_ccm() {
            ccm_shutdown(&*ccm, target.as_ref());
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), target.as_ref()) {
            for n in SHUTDOWN_NOTIFICATIONS {
                ms2.remove_notification(t, n);
            }
        }
        if let Some(cs) = ctx().try_command_server() {
            for id in SHUTDOWN_COMMANDS {
                command_server_unregister(&*cs, id);
            }
        }
        pump();
        self.st.borrow_mut().initialized = 0;
        true
    }
}

impl Drop for City {
    /// Shuts the city down. The remaining fields are then dropped by their own `Drop` implementations.
    fn drop(&mut self) {
        self.shutdown_impl();
        // The city slot is not touched here: the app empties it when it releases the city
        // (`Application::release_city`). Reading the slot here also panicked when the drop came from
        // the thread-local's own destructor (thread exit).
    }
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for City {
    // Interface IDs `1`, `0x66ba4db5` and `0x8990c372` return this city; `0x452294aa` returns the message target; `0xe4fda3d4` returns the serializable interface.
    // Any other ID is passed to the property holder.
    // Adding a reference increments the count.
    // Releasing decrements the count while it is 2 or more; otherwise it runs shutdown and frees the object (here the owner's last `Rc` drops), returning 0.
    framework::interfaces! { City [ref_count => City::shutdown_impl] {
        dyn Object,
        dyn CityInterface,
        id IID_CITY_8990C372 => |o| {
            Some(framework::answer!(dyn CityInterface, o.clone()))
        },
        dyn MessageTarget2Interface,
        dyn Serializable,
        _ => |o| o.property_holder.clone() as framework::DynObj,
    } }
}

impl MessageTarget2Interface for City {
    /// Forwards messages to [`City::do_message_impl`].
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

macro_rules! getter {
    ($($name:ident, $f:ident, $t:ty;)*) => {$(
        fn $name(&self) -> Option<Rc<$t>> {
            self.$f.borrow().clone()
        }
    )*};
}

impl CityInterface for City {
    /// Initialises the city by delegating to [`City::init_impl`].
    fn init(&self) -> bool {
        self.init_impl()
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Returns the city serial number.
    fn get_city_serial_number(&self) -> i32 {
        self.st.borrow().city_serial_number.cast_signed()
    }

    /// Sets the city serial number.
    fn set_city_serial_number(&self, serial: u32) {
        self.st.borrow_mut().city_serial_number = serial;
    }

    /// Increments the new-occupant serial counter and returns the value.
    fn get_new_occupant_serial_number(&self) -> i32 {
        let n = self.st.borrow().new_occupant_serial_number.wrapping_add(1);
        self.st.borrow_mut().new_occupant_serial_number = n;
        n.cast_signed()
    }

    /// Reads the original language and country into the two output parameters.
    fn get_original_language_and_country(&self, out_language: &mut i32, out_country: &mut i32) -> bool {
        *out_language = self.st.borrow().original_language;
        *out_country = self.st.borrow().original_country;
        true
    }

    /// Reads the last-used language and country into the two output parameters.
    fn get_last_language_and_country(&self, out_language: &mut i32, out_country: &mut i32) -> bool {
        *out_language = self.st.borrow().last_language;
        *out_country = self.st.borrow().last_country;
        true
    }

    /// Copies the city save file path into the output string.
    fn get_city_save_file_path(&self, out_path: &mut EngineString) {
        out_path.copy_from(&self.st.borrow().save_file_path);
    }

    /// Stores the city save file path.
    fn set_city_save_file_path(&self, path: &EngineString) {
        self.st.borrow_mut().save_file_path.copy_from(path);
    }

    /// Copies the city name into the output string.
    fn get_city_name(&self, out_name: &mut EngineString) {
        out_name.copy_from(&self.st.borrow().city_name);
    }

    /// The first name ever set is also stored in a separate slot.
    /// The new name is truncated to 128 bytes, and the city-name-changed message is posted to the message server with this city as the attached object, without checking that the server exists.
    fn set_city_name(&self, name: &EngineString) {
        {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            if st.original_city_name.strlen() == 0 {
                st.original_city_name.copy_from(&st.city_name);
            }
            st.city_name.copy_from(name);
            ::av_lib::utility::limit_string_length(
                &mut st.city_name,
                128,
                &av_win::controls::value_support::get_char_length,
            );
        }
        let msg = self.city_message(MSG_CITY_NAME_CHANGED);
        sl_ms2().expect("SL::spMS2 (not checked)").message_post(&msg, false);
    }

    /// Returns whether the city name has changed.
    fn get_city_name_changed(&self) -> bool {
        self.st.borrow().city_name_changed != 0
    }

    /// Sets the city-name-changed flag.
    fn set_city_name_changed(&self, changed: bool) {
        self.st.borrow_mut().city_name_changed = u8::from(changed);
    }

    /// Copies the mayor name into the output string.
    fn get_mayor_name(&self, out_name: &mut EngineString) {
        out_name.copy_from(&self.st.borrow().mayor_name);
    }

    /// The first mayor name ever set is stored in a separate slot. The new name is truncated to 128 bytes, and the mayor-name-changed message is posted as for the city name.
    fn set_mayor_name(&self, name: &EngineString) {
        {
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            if st.original_mayor_name.strlen() == 0 {
                // Reads the city name, not the mayor name.
                st.original_mayor_name.copy_from(&st.city_name);
            }
            st.mayor_name.copy_from(name);
            cut_bytes(&mut st.mayor_name, 128);
        }
        let msg = self.city_message(MSG_MAYOR_NAME_CHANGED);
        sl_ms2().expect("SL::spMS2 (not checked)").message_post(&msg, false);
    }

    /// Copies the city description into the output string.
    fn get_city_description(&self, out_description: &mut EngineString) {
        out_description.copy_from(&self.st.borrow().city_description);
    }

    /// The first description ever set is stored in a separate slot. The new description is truncated to 256 bytes. No message is posted.
    fn set_city_description(&self, description: &EngineString) {
        let mut st = self.st.borrow_mut();
        let st = &mut *st;
        if st.original_city_description.strlen() == 0 {
            st.original_city_description.copy_from(&st.city_description);
        }
        st.city_description.copy_from(description);
        cut_bytes(&mut st.city_description, 256);
    }

    /// Returns the birth date.
    fn get_birth_date(&self) -> i32 {
        self.st.borrow().birth_date.cast_signed()
    }

    /// Sets the city's birth date.
    fn set_birth_date(&self, date: u32) {
        self.st.borrow_mut().birth_date = date;
    }

    /// Returns whether the city has been established.
    fn get_established(&self) -> bool {
        self.st.borrow().established != 0
    }

    /// Only acts when the value actually changes: stores the new established flag, then sends the message `651370181 - a0` (void1, with this city as the `Object`) through the message-send service, then calls `SetCityEstablished(a0)` on the simulator.
    /// Neither the message send nor the simulator call is null-checked.
    fn set_established(&self, established: bool) {
        if (self.st.borrow().established != 0) == established {
            return;
        }
        self.st.borrow_mut().established = u8::from(established);
        let msg = self.city_message(MSG_CITY_ESTABLISHED_BASE.wrapping_sub(u32::from(established)));
        sl_ms2().expect("SL::spMS2 (not checked)").message_send(&msg);
        let sim = self.simulator.borrow().clone();
        sim.expect("cSC4City+0x258 (not checked)").set_city_established(established);
    }

    /// Returns the city's difficulty level, stored as a 4-byte value.
    fn get_difficulty_level(&self) -> i32 {
        self.st.borrow().difficulty_level
    }

    /// Stores the difficulty level as a 4-byte value.
    fn set_difficulty_level(&self, level: City_DifficultyLevel) {
        self.st.borrow_mut().difficulty_level = level.0.cast_signed();
    }

    /// Returns the world position through the two output references.
    fn get_world_position(&self, out_longitude: &mut f32, out_latitude: &mut f32) {
        *out_longitude = self.st.borrow().world_longitude;
        *out_latitude = self.st.borrow().world_latitude;
    }

    /// Sets the world position, clamping the first value to [-180, 180] and the second to [-90, 90]. NaN values pass through unchanged.
    fn set_world_position(&self, longitude: f32, latitude: f32) {
        let clamped_lon = if 180.0f32 < longitude { 180.0 } else { longitude };
        self.st.borrow_mut().world_longitude = if -180.0f32 > clamped_lon { -180.0 } else { clamped_lon };
        let clamped_lat = if 90.0f32 < latitude { 90.0 } else { latitude };
        self.st.borrow_mut().world_latitude = if -90.0f32 > clamped_lat { -90.0 } else { clamped_lat };
    }

    /// Returns the world base elevation.
    fn get_world_base_elevation(&self) -> f32 {
        self.st.borrow().world_base_elevation
    }

    /// Sets the world base elevation.
    fn set_world_base_elevation(&self, elevation: f32) {
        self.st.borrow_mut().world_base_elevation = elevation;
    }

    /// Returns 1 for a northern-hemisphere city (latitude above zero), otherwise 2.
    fn get_world_hemisphere(&self) -> i32 {
        if self.st.borrow().world_latitude > 0.0 { 1 } else { 2 }
    }

    getter! {
        // Returns the demolition utility (`dyn DemolitionInterface`).
        get_demolition_utility, demolition_utility, dyn DemolitionInterface;
        // Returns the history warehouse (`dyn HistoryWarehouseInterface`).
        get_history_warehouse, history_warehouse, dyn HistoryWarehouseInterface;
        // Returns the lot manager (`dyn LotManager`).
        get_lot_manager, lot_manager, dyn LotManager;
        // Returns the occupant manager (`dyn OccupantManagerInterface`).
        get_occupant_manager, occupant_manager, dyn OccupantManagerInterface;
        // Returns the prop manager (`dyn PropManagerInterface`).
        get_prop_manager, prop_manager, dyn PropManagerInterface;
        // Returns the zone manager (`dyn ZoneManagerInterface`).
        get_zone_manager, zone_manager, dyn ZoneManagerInterface;
        // Returns the lot configuration manager (`dyn LotConfigurationManagerInterface`).
        get_lot_configuration_manager, lot_configuration_manager, dyn LotConfigurationManagerInterface;
        // Returns the network manager (`dyn NetworkManagerInterface`).
        get_network_manager, network_manager, dyn NetworkManagerInterface;
        // Returns the dispatch manager (`dyn DispatchManagerInterface`).
        get_dispatch_manager, dispatch_manager, dyn DispatchManagerInterface;
        // Returns the traffic network (`dyn TrafficNetworkMapInterface`).
        get_traffic_network, traffic_network, dyn TrafficNetworkMapInterface;
        // Returns the prop developer (`dyn PropDeveloperInterface`).
        get_prop_developer, prop_developer, dyn PropDeveloperInterface;
        // Returns the network lot manager (`dyn NetworkLotManagerInterface`).
        get_network_lot_manager, network_lot_manager, dyn NetworkLotManagerInterface;
        // Returns the vehicle manager (`dyn AutomataManagerInterface`).
        get_vehicle_manager, vehicle_manager, dyn AutomataManagerInterface;
        // Returns the pedestrian manager (`dyn AutomataManagerInterface`).
        get_pedestrian_manager, pedestrian_manager, dyn AutomataManagerInterface;
        // Returns the aircraft manager (`dyn AutomataManagerInterface`).
        get_aircraft_manager, aircraft_manager, dyn AutomataManagerInterface;
        // Returns the watercraft manager (`dyn AutomataManagerInterface`).
        get_watercraft_manager, watercraft_manager, dyn AutomataManagerInterface;
        // Returns the automata controller manager (`dyn AutomataControllerManagerInterface`).
        get_automata_controller_manager, automata_controller_manager, dyn AutomataControllerManagerInterface;
        // Returns the automata script system (`dyn AutomataScriptSystemInterface`).
        get_automata_script_system, automata_script_system, dyn AutomataScriptSystemInterface;
        // Returns the city situation manager (`dyn CitySituationManagerInterface`).
        get_city_situation_manager, city_situation_manager, dyn CitySituationManagerInterface;
        // Returns the simulator (`dyn SimulatorInterface`).
        get_simulator, simulator, dyn SimulatorInterface;
        // Returns the aura simulator (`dyn AuraSimulatorInterface`).
        get_aura_simulator, aura_simulator, dyn AuraSimulatorInterface;
        // Returns the budget simulator (`dyn BudgetSimulatorInterface`).
        get_budget_simulator, budget_simulator, dyn BudgetSimulatorInterface;
        // Returns the building development simulator (`dyn BuildingDevelopmentSimulatorInterface`).
        get_building_development_simulator, building_development_simulator, dyn BuildingDevelopmentSimulatorInterface;
        // Returns the commercial simulator (`dyn CommercialSimulatorInterface`).
        get_commercial_simulator, commercial_simulator, dyn CommercialSimulatorInterface;
        // Returns the crime simulator (`dyn CrimeSimulatorInterface`).
        get_crime_simulator, crime_simulator, dyn CrimeSimulatorInterface;
        // Returns the demand simulator (`dyn DemandSimulatorInterface`).
        get_demand_simulator, demand_simulator, dyn DemandSimulatorInterface;
        // Returns the fire protection simulator (`dyn FireProtectionSimulatorInterface`).
        get_fire_protection_simulator, fire_protection_simulator, dyn FireProtectionSimulatorInterface;
        // Returns the flammability simulator (`dyn FlammabilitySimulatorInterface`).
        get_flammability_simulator, flammability_simulator, dyn FlammabilitySimulatorInterface;
        // Returns the flora simulator (`dyn FloraSimulatorInterface`).
        get_flora_simulator, flora_simulator, dyn FloraSimulatorInterface;
        // Returns the industrial simulator (`dyn IndustrialSimulatorInterface`).
        get_industrial_simulator, industrial_simulator, dyn IndustrialSimulatorInterface;
        get_land_value_simulator, land_value_simulator, dyn LandValueSimulatorInterface;
        get_neighbors_simulator, neighbors_simulator, dyn NeighborsSimulatorInterface;
        get_ordinance_simulator, ordinance_simulator, dyn OrdinanceSimulatorInterface;
        get_plumbing_simulator, plumbing_simulator, dyn PlumbingSimulatorInterface;
        get_police_simulator, police_simulator, dyn PoliceSimulatorInterface;
        get_pollution_simulator, pollution_simulator, dyn PollutionSimulatorInterface;
        get_power_simulator, power_simulator, dyn PowerSimulatorInterface;
        get_residential_simulator, residential_simulator, dyn ResidentialSimulatorInterface;
        get_traffic_simulator, traffic_simulator, dyn TrafficSimulatorInterface;
        get_weather_simulator, weather_simulator, dyn WeatherSimulatorInterface;
        get_my_sim_agent_simulator, my_sim_agent_simulator, dyn MySimAgentSimulatorInterface;
        get_disaster_layer, disaster_layer, dyn DisasterLayerInterface;
        get_civic_building_simulator, civic_building_simulator, dyn CivicBuildingSimulatorInterface;
        get_park_manager, park_manager, dyn ParkManagerInterface;
        get_zone_developer, zone_developer, dyn ZoneDeveloperInterface;
        get_seaport_developer, seaport_developer, dyn SeaportDeveloperInterface;
        get_airport_developer, airport_developer, dyn AirportDeveloperInterface;
        get_landfill_developer, landfill_developer, dyn LandfillDeveloperInterface;
        get_lot_developer, lot_developer, dyn LotDeveloperInterface;
        get_tract_developer, tract_developer, dyn TractDeveloperInterface;
        get_advisor_system, advisor_system, dyn AdvisorSystemInterface;
        get_tutorial_system, tutorial_system, dyn TutorialSystemInterface;
        get_surface_water, surface_water, dyn SurfaceWaterInterface;
        get_terrain, terrain, dyn TerrainInterface;
        get_effects_manager, effects_manager, dyn EffectsManagerInterface;
        get24_hour_clock, clock24, dyn TwentyFourHourClockInterface;
    }

    /// Classifies the city by its larger side: 0 for a 64-cell city, 1 for 128 cells, 3 for a giant city past 256
    /// cells on either axis, and 2 for any other size. A square city is classed by its side, as in the original.
    fn get_city_size_type(&self) -> i32 {
        let cell_count = {
            let st = self.st.borrow();
            st.cell_count_x.max(st.cell_count_z)
        };
        if cell_count > 256 {
            return GIANT_SIZE_TYPE;
        }
        let size_type = if cell_count == 128 { 1 } else { 2 };
        if cell_count == 64 { 0 } else { size_type }
    }

    /// Sets the city size and derives the cell counts by multiplying by 0.0625 (1/16) and truncating toward zero.
    /// Returns false, and changes nothing, if the city is already initialized.
    fn set_size(&self, width: f32, height: f32) -> bool {
        if self.st.borrow().initialized != 0 {
            return false;
        }
        self.st.borrow_mut().size_x = width;
        self.st.borrow_mut().size_z = height;
        self.st.borrow_mut().cell_count_x = cvttss2si(width * 0.0625);
        self.st.borrow_mut().cell_count_z = cvttss2si(height * 0.0625);
        true
    }

    fn size_x(&self) -> f32 {
        self.st.borrow().size_x
    }

    fn size_z(&self) -> f32 {
        self.st.borrow().size_z
    }

    fn cell_width_x(&self) -> f32 {
        self.st.borrow().cell_width_x
    }

    fn cell_width_z(&self) -> f32 {
        self.st.borrow().cell_width_z
    }

    fn cell_count_x(&self) -> i32 {
        self.st.borrow().cell_count_x
    }

    fn cell_count_z(&self) -> i32 {
        self.st.borrow().cell_count_z
    }

    /// Maps a world position to cell indices as floor(x / 16), using a round-to-even float trick.
    fn position_to_cell(&self, x: f32, z: f32, out_cell_x: &mut i32, out_cell_z: &mut i32) {
        // The two operand orders are the original's; keep both spelled out.
        #[allow(clippy::if_same_then_else)]
        fn cell(v: f32, half_first: bool) -> i32 {
            let t = if half_first { (-0.5f32 + v) + 12582912.0f32 } else { (v + -0.5f32) + 12582912.0f32 };
            let b = t.to_bits().cast_signed();
            let lo = b.wrapping_sub(1262485504);
            let hi = b.wrapping_sub(1262485503);
            if v == hi.to_f32_lossy() { hi } else { lo }
        }
        *out_cell_x = cell(x * 0.0625, false);
        *out_cell_z = cell(z * 0.0625, true);
    }

    fn cell_corner_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.to_f32_lossy() * self.st.borrow().cell_width_x;
        *out_z = z.to_f32_lossy() * self.st.borrow().cell_width_z;
    }

    fn cell_center_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = (x.to_f32_lossy() + 0.5) * self.st.borrow().cell_width_x;
        *out_z = (z.to_f32_lossy() + 0.5) * self.st.borrow().cell_width_z;
    }

    fn location_is_in_bounds(&self, x: f32, z: f32) -> bool {
        x >= 0.0 && z >= 0.0 && self.st.borrow().size_x > x && self.st.borrow().size_z > z
    }

    fn cell_is_in_bounds(&self, x: i32, z: i32) -> bool {
        !(x < 0 || z < 0 || self.st.borrow().cell_count_x <= x) && self.st.borrow().cell_count_z > z
    }

    fn cell_corner_is_in_bounds(&self, x: i32, z: i32) -> bool {
        !(x < 0 || z < 0 || self.st.borrow().cell_count_x < x) && self.st.borrow().cell_count_z >= z
    }

    /// Toggles simulation time between 0 and 1: when it reads 0 it is set to 1, otherwise to 0. Does nothing without a simulator.
    fn toggle_simulation_mode(&self) {
        let sim = self.simulator.borrow().clone();
        if let Some(sim) = sim {
            if sim.get_sim_time() == 0 {
                sim.set_sim_time(1);
            } else {
                sim.set_sim_time(0);
            }
        }
    }

    /// Reports whether the city is in city-time simulation mode: true when there is no simulator, otherwise when the sim time is 0.
    fn is_in_city_time_simulation_mode(&self) -> bool {
        let sim = self.simulator.borrow().clone();
        match sim {
            None => true,
            Some(s) => s.get_sim_time() == 0,
        }
    }

    /// Decrements the save-disable counter, stopping at zero.
    fn enable_save(&self) {
        if self.st.borrow().save_disable_count != 0 {
            {
                let mut st = self.st.borrow_mut();
                st.save_disable_count = st.save_disable_count.wrapping_sub(1);
            }
        }
    }

    /// Increments the save-disable counter. Saving is blocked while it is non-zero.
    fn disable_save(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.save_disable_count = st.save_disable_count.wrapping_add(1);
        }
    }

    /// Saving is disabled while the save-disable counter is non-zero.
    fn is_save_disabled(&self) -> bool {
        self.st.borrow().save_disable_count != 0
    }

    /// Increments the UI lock counter.
    fn ui_increase_lock_count(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.ui_lock_count = st.ui_lock_count.wrapping_add(1);
        }
    }

    /// Decrements the UI lock counter, stopping at zero.
    fn ui_decrease_lock_count(&self) {
        if self.st.borrow().ui_lock_count != 0 {
            {
                let mut st = self.st.borrow_mut();
                st.ui_lock_count = st.ui_lock_count.wrapping_sub(1);
            }
        }
    }

    /// Returns the UI lock counter.
    fn ui_get_lock_count(&self) -> i32 {
        self.st.borrow().ui_lock_count
    }

    /// Asks the terrain and the flora simulator, each if present, to save their obliterated state into the segment. Their results are ignored; always returns true.
    fn save_obliterated(&self, persist_segment: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let terrain = self.terrain.borrow().clone();
        if let Some(t) = terrain {
            t.save_obliterated(persist_segment);
        }
        let flora = self.flora_simulator.borrow().clone();
        if let Some(f) = flora {
            f.save_obliterated(persist_segment);
        }
        true
    }
}

/// Type and group of the thumbnail bitmap records: the key's first 8 bytes are `0x4a2482bb_8a2482b9`.
pub const K_THUMBNAIL_BITMAP_TYPE: u32 = 0x8a24_82b9;
pub const K_THUMBNAIL_GROUP: u32 = 0x4a24_82bb;
/// Record type of the string records: opened with mode 3 and read through the persist-DB serial record interface.
pub const K_STRING_RECORD_TYPE: u32 = 0x2026_960b;

/// Largest thumbnail file the writer accepts: 4999999 bytes.
pub const K_MAX_THUMBNAIL_FILE_SIZE: u32 = 4_999_999;
/// String records hold `"Temp"` followed by the default bitmap file extension.
const K_THUMBNAIL_STRING_PREFIX: &str = "Temp";

/// Returns the file's length, or -1 if it cannot be opened: opens the existing file for reading, queries its length, then closes it.
fn file_get_length(path: &str) -> u32 {
    let mut file = framework::file::DiskFile::with_path(path);
    if file.open(framework::file::AccessMode::Read, framework::file::CreateDisposition::OpenExisting, 1).is_err() {
        return u32::MAX;
    }
    // The file length is a signed int, so a failed size query also gives -1.
    let n = file.length().map_or(u32::MAX, framework::cast::IntCast::trunc::<u32>);
    file.close();
    n
}

/// Reads into the buffer; succeeds only if the number of bytes read equals the whole request.
fn file_read_all(file: &mut framework::file::DiskFile, buf: &mut [u8]) -> bool {
    let mut done = 0;
    while done < buf.len() {
        match file.read(&mut buf[done..]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => done += n,
        }
    }
    true
}

/// Writes a thumbnail file as a bitmap record. Fails if the file is longer than 4999999 bytes or its length cannot be read. Otherwise the file is opened read-only and read whole into a buffer, then written as a record of type 0x8a2482b9 and group 0x4a2482bb with the given instance (key's first 8 bytes 0x4a2482bb8a2482b9). The result is the low byte of the record write. A failed open or read returns false without writing.
pub fn write_city_region_view_thumbnail_bitmap_file(
    seg: &dyn PersistDBSegment,
    path: &EngineString,
    instance: u32,
) -> bool {
    let len = file_get_length(path.as_str());
    if len > K_MAX_THUMBNAIL_FILE_SIZE {
        return false;
    }
    let mut file = framework::file::DiskFile::with_path(path.as_str());
    if file.open(framework::file::AccessMode::Read, framework::file::CreateDisposition::OpenExisting, 1).is_err() {
        return false;
    }
    // `operator new[]`: uninitialized in the original, filled by the read.
    let mut data = vec![0u8; len as usize];
    let ok = if file_read_all(&mut file, &mut data) {
        let key =
            PersistResourceKey { type_id: K_THUMBNAIL_BITMAP_TYPE, group_id: K_THUMBNAIL_GROUP, instance_id: instance };
        seg.write_record(&key, data.as_mut_ptr().cast::<std::ffi::c_void>(), len).trunc::<u8>() != 0
    } else {
        false
    };
    drop(data);
    file.close();
    ok
}

/// Closes the record through the persist-DB record interface before it is released; the result is ignored.
fn persist_db_record_close(rec: &dyn PersistDBRecord) {
    rec.close();
}

/// Writes a string record into the segment: opens a record of type 0x2026960b with the given group and instance in mode 3, returning false if that fails. If the record also offers the serial interface, sets its string field and returns the low byte of that result; otherwise returns false. The record is closed and released in both cases.
pub fn write_string_record(seg: &dyn PersistDBSegment, group: u32, instance: u32, s: &EngineString) -> bool {
    let key = PersistResourceKey { type_id: K_STRING_RECORD_TYPE, group_id: group, instance_id: instance };
    let Some(rec) = seg.open_record(&key, 3) else {
        return false;
    };
    let ok = match Rc::clone(&rec).as_serial_record() {
        None => false,
        Some(serial) => {
            let r = serial.set_field_string(s);
            drop(serial);
            r
        }
    };
    persist_db_record_close(&*rec);
    drop(rec);
    ok
}

/// Creates a temporary path name with the given extension, written to `out`.
fn file_make_temp_path_name(out: &mut EngineString, ext: &EngineString) -> bool {
    framework::file::make_temp_path_name(out, Some(ext))
}

/// Saves the buffer to the file at the path at the given quality, using a freshly created local factory. The buffer is used without a null check, so a null buffer is not handled.
fn gimex_factory_save_to_file(
    path: &EngineString,
    buf: Option<&Rc<dyn graphic::buffer::BufferInterface>>,
    quality: u32,
) -> bool {
    let buf = buf.expect("cGZGimexFactory::SaveToFile: null cIGZBuffer (dereferenced unchecked)");
    crate::app_statics::new_gimex_factory().save_to_file_2(path, &**buf, quality)
}

/// Writes the city region-view thumbnail records. Returns false if no temp path with the default bitmap extension can be made. Buffer 0 is required: it is saved to the temp file at quality 100, then written as the bitmap record (instance 0) and the string record "Temp" plus the extension (group 0x4a2482bb, instance 1); any failure leaves the result false.
/// Buffers 1 to 3 are optional (instances 2/3, 4/5, 6/7). While the result is still true, each is saved and, if the save worked, written as a bitmap record; its string record is then written while the result is still true. A failed save of 1 to 3 does not clear the result.
/// Finally the temp file is removed, ignoring the result.
pub fn write_city_region_view_thumbnails(
    seg: &dyn PersistDBSegment,
    b0: Option<&Rc<dyn graphic::buffer::BufferInterface>>,
    b1: Option<&Rc<dyn graphic::buffer::BufferInterface>>,
    b2: Option<&Rc<dyn graphic::buffer::BufferInterface>>,
    b3: Option<&Rc<dyn graphic::buffer::BufferInterface>>,
) -> bool {
    let mut path = EngineString::new();
    let ext = EngineString::from_str(::av_lib::load_save_region_view_thumbnail::K_DEFAULT_BITMAP_FILE_EXTENSION);
    if !file_make_temp_path_name(&mut path, &ext) {
        return false;
    }
    let name = || EngineString::from_str(&format!("{K_THUMBNAIL_STRING_PREFIX}{}", ext.as_str()));
    // Buffer 0 goes to SaveToFile without a null check (the factory decides).
    let mut ok = gimex_factory_save_to_file(&path, b0, 100)
        && write_city_region_view_thumbnail_bitmap_file(seg, &path, 0)
        && write_string_record(seg, K_THUMBNAIL_GROUP, 1, &name());
    for (buf, inst) in [(b1, 2u32), (b2, 4), (b3, 6)] {
        let Some(buf) = buf else { continue };
        if ok && gimex_factory_save_to_file(&path, Some(buf), 100) {
            ok = write_city_region_view_thumbnail_bitmap_file(seg, &path, inst);
        }
        if ok {
            ok = write_string_record(seg, K_THUMBNAIL_GROUP, inst + 1, &name());
        }
    }
    let _ = framework::file::DiskFile::delete(path.as_str());
    ok
}

// Retained records, save and lock counters, and the region view thumbnail.

/// Group of the retained records.
pub const K_RETAINED_RECORDS_GROUP: u32 = 0xab85_e27d;
/// Maximum size, in bytes, of a retained record that is read: 10000000.
pub const K_RETAINED_RECORD_MAX_SIZE: u32 = 10_000_000;
/// Type of the default region-view thumbnail images. Their key's first 8 bytes are 0x6a1eed2c856ddbac.
pub const K_DEFAULT_THUMBNAIL_TYPE: u32 = 0x856d_dbac;
pub const K_DEFAULT_THUMBNAIL_GROUP: u32 = 0x6a1e_ed2c;
/// ARGB image instance ids for the default thumbnail, indexed by city size type: small, medium, large.
pub const K_DEFAULT_THUMBNAIL_ARGB_INSTANCES: [u32; 3] = [0x6a23_1946, 0xea23_195d, 0x0a23_12d9];
/// Mask image instance ids for the default thumbnail, indexed by city size type: small, medium, large.
pub const K_DEFAULT_THUMBNAIL_MASK_INSTANCES: [u32; 3] = [0x6a23_1947, 0xea23_195e, 0x0a23_12d8];

/// Resource key list that retained-record reading uses: it reports its size and gives keys by index. A segment fills it through the key list's insert method.
#[derive(Default)]
pub struct PersistResourceKeyListCom {
    pub keys: RefCell<Vec<PersistResourceKey>>,
}

/// Interface ID of the resource key list's COM interface.
pub const IID_GZ_PERSIST_RESOURCE_KEY_LIST: u32 = 0x656b_8f12;

impl PersistResourceKeyListCom {
    /// An empty list.
    pub fn new() -> Rc<Self> {
        Rc::new(PersistResourceKeyListCom { keys: RefCell::new(Vec::new()) })
    }
    /// Inserts a key at the end of the list if it is not already present.
    pub fn insert(&self, key: PersistResourceKey) {
        let mut k = self.keys.borrow_mut();
        if !k.iter().any(|x| x.type_id == key.type_id && x.group_id == key.group_id && x.instance_id == key.instance_id)
        {
            k.push(key);
        }
    }
    /// Number of keys in the list.
    pub fn size(&self) -> u32 {
        self.keys.borrow().len().trunc::<u32>()
    }
    /// Returns the key at the given index.
    pub fn get_key(&self, i: u32) -> PersistResourceKey {
        let k = &self.keys.borrow()[i as usize];
        PersistResourceKey { type_id: k.type_id, group_id: k.group_id, instance_id: k.instance_id }
    }
}

impl Object for PersistResourceKeyListCom {
    // Exposes the key list through the default interface (ID 1) and the key-list interface.
    framework::interfaces! { PersistResourceKeyListCom {
        dyn Object,
        dyn PersistResourceKeyListInterface,
    } }
}
impl PersistResourceKeyListInterface for PersistResourceKeyListCom {
    /// Appends the key to the end of the list; duplicates are kept. Returns true.
    fn insert(&self, key: &PersistResourceKey) -> bool {
        self.keys.borrow_mut().push(PersistResourceKey {
            type_id: key.type_id,
            group_id: key.group_id,
            instance_id: key.instance_id,
        });
        true
    }
    /// Number of keys in the list.
    fn size(&self) -> u32 {
        PersistResourceKeyListCom::size(self)
    }
    /// Returns the key at the given index.
    fn get_key(&self, i: u32) -> PersistResourceKey {
        PersistResourceKeyListCom::get_key(self, i)
    }
}

/// COM wrapper over [`crate::city::PersistResourceKeyFilterByGroup`], exposing its key-inclusion check.
pub struct PersistResourceKeyFilterByGroupCom {
    pub filter: crate::city::PersistResourceKeyFilterByGroup,
}

impl Object for PersistResourceKeyFilterByGroupCom {
    // Exposes the default interface (ID 1).
    framework::interfaces! { PersistResourceKeyFilterByGroupCom {
        dyn Object,
    } }
}
impl PersistResourceKeyFilter for PersistResourceKeyFilterByGroupCom {
    /// Reports whether a key is included by the group filter.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        persist::ResourceKeyFilter::is_key_included(&self.filter, key)
    }
}

/// Reads a binary record into the vector. `GetRecordSize` gives the record's size. A size above `max` (0xffffffff, meaning no limit, which is included) returns false. Otherwise the vector is resized to that size (grown with zeros or cut), and `ReadRecord` fills it. Returns true when the count `ReadRecord` returns equals the size it leaves in its in/out argument.
pub fn read_binary_record(
    seg: &dyn PersistDBSegment,
    key: &PersistResourceKey,
    buffer: &mut Vec<u8>,
    max: u32,
) -> bool {
    let size = seg.get_record_size(key);
    if size > max {
        return false;
    }
    buffer.resize(size as usize, 0);
    let mut n = size;
    let r = seg.read_record(key, buffer.as_mut_ptr().cast::<std::ffi::c_void>(), &mut n);
    r == n
}

/// The record keys that `write_region_view_thumbnail` copies from the previous save: the bitmap (instances 0 and 2) and the string records (instances 1 and 3), all in group 0x4a2482bb (the u64s 0x4a2482bb8a2482b9 and 0x4a2482bb2026960b).
const PREVIOUS_THUMBNAIL_KEYS: [(u32, u32); 4] =
    [(K_THUMBNAIL_BITMAP_TYPE, 0), (K_STRING_RECORD_TYPE, 1), (K_THUMBNAIL_BITMAP_TYPE, 2), (K_STRING_RECORD_TYPE, 3)];

/// One record of the old save into `seg`: `GetRecordSize` returns -1 when absent; `new[]`,
/// `ReadRecord` and, when it returned non-zero, `WriteRecord` with the size `ReadRecord` left.
/// `None` when absent or unread, else `WriteRecord`'s low byte.
fn copy_record(old: &dyn PersistDBSegment, seg: &dyn PersistDBSegment, key: &PersistResourceKey) -> Option<bool> {
    let mut size = old.get_record_size(key);
    if size == u32::MAX || size > K_RETAINED_RECORD_MAX_SIZE {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    if old.read_record(key, buf.as_mut_ptr().cast::<std::ffi::c_void>(), &mut size) == 0 {
        return None;
    }
    Some(seg.write_record(key, buf.as_mut_ptr().cast::<std::ffi::c_void>(), size).trunc::<u8>() != 0)
}

impl City {
    /// Returns the city's class ID, 0x8990c372.
    pub fn get_gzclsid(&self) -> u32 {
        0x8990_c372
    }

    /// Clears the retained-records list. Then lists the segment's keys in group 0xab85e27d and, for each key, pushes it onto the list and reads its record into it (size limit 10000000). Always returns true. If a read fails, the element just pushed is removed again.
    pub fn read_retained_records(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        self.st.borrow_mut().retained_records.clear();
        let filter: Rc<dyn PersistResourceKeyFilter> = Rc::new(PersistResourceKeyFilterByGroupCom {
            filter: crate::city::PersistResourceKeyFilterByGroup::new(K_RETAINED_RECORDS_GROUP),
        });
        let list_c = PersistResourceKeyListCom::new();
        let list: Rc<dyn PersistResourceKeyListInterface> = list_c.clone();
        seg.get_resource_key_list(Some(&list), Some(&filter));
        let n = list_c.size();
        for i in 0..n {
            let key = list_c.get_key(i);
            let mut data = Vec::new();
            let ok = read_binary_record(&**seg, &key, &mut data, K_RETAINED_RECORD_MAX_SIZE);
            if ok {
                self.st.borrow_mut().retained_records.push(RetainedRecordData { key, data });
            }
        }
        true
    }

    /// Writes each retained record to the segment in list order, ignoring individual write results. Always returns false.
    pub fn write_retained_records(&self, seg: &dyn PersistDBSegment) -> bool {
        // Taken out so no borrow is held across the segment callbacks.
        let mut recs = std::mem::take(&mut self.st.borrow_mut().retained_records);
        for r in recs.iter_mut() {
            let len = r.data.len().trunc::<u32>();
            seg.write_record(&r.key, r.data.as_mut_ptr().cast::<std::ffi::c_void>(), len);
        }
        self.st.borrow_mut().retained_records = recs;
        false
    }

    /// Writes the region-view thumbnail records into `seg`. A forced write clears the city's thumbnail-done flag and copies. Otherwise, if the flag is zero it copies, and if the flag is set it renders instead. Copying opens the save at `path` if that file exists, and moves its thumbnail records to `seg`, starting with instance 0. If instance 0 is absent, unread or not written, the copy stops. The old save is then closed. If there is no file or the copy fails, a thumbnail is rendered, falling back to the default thumbnail if rendering returns false. Finally the done-flag is set.
    pub fn write_region_view_thumbnail(&self, seg: &Rc<dyn PersistDBSegment>, path: &EngineString, force: bool) {
        // This exists only in Avenue: mods hear the save begin and end around the thumbnail capture.
        let _mods = ::av_sim::tract_developer::CitySaveNotice::begin();
        if force {
            self.st.borrow_mut().write_region_thumbnail = 0;
        }
        let copied = if self.st.borrow().write_region_thumbnail == 0 && framework::file::DiskFile::exists(path.as_str())
        {
            match ::av_lib::load_save_help_extra::open_save_game(path, false, true) {
                Some(old) => {
                    let key = |(t, i): (u32, u32)| PersistResourceKey {
                        type_id: t,
                        group_id: K_THUMBNAIL_GROUP,
                        instance_id: i,
                    };
                    let ok = copy_record(&*old, &**seg, &key(PREVIOUS_THUMBNAIL_KEYS[0])).unwrap_or(false);
                    if ok {
                        for k in &PREVIOUS_THUMBNAIL_KEYS[1..] {
                            copy_record(&*old, &**seg, &key(*k));
                        }
                    }
                    ::av_lib::load_save_help_extra::close_save_game(&*old);
                    ok
                }
                None => false,
            }
        } else {
            false
        };
        if !copied && !write_city_region_view_thumbnail(seg) {
            write_default_city_region_view_thumbnail(&**seg);
        }
        self.st.borrow_mut().write_region_thumbnail = 1;
    }
}

/// Creates a new graphics buffer. Creation through the graphics system always succeeds.
fn gs_create_buffer() -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let gs = ctx().gs();
    let gs = gs;
    gs.create_buffer()
}

/// Buffer lock flags used by the thumbnail code: 64 for read, 0x8040 (32832) for write-discard, and 0x8010 (32784) for write.
const LOCK_READ: u32 = 64;
const LOCK_WRITE_ALL: u32 = 0x8040;
const LOCK_WRITE: u32 = 0x8010;

/// The rounded per-byte mean of four ARGB pixels with alpha dropped:
/// `((sum(p & 0x30303) + 2 & 0xc0c0c) + sum(p & 0xfcfcfc)) >> 2`.
fn average_4_pixels(p: [u32; 4]) -> u32 {
    let hi =
        (p[0] & 0xfcfcfc).wrapping_add(p[1] & 0xfcfcfc).wrapping_add(p[2] & 0xfcfcfc).wrapping_add(p[3] & 0xfcfcfc);
    let lo = (p[2] & 0x30303)
        .wrapping_add((p[1] & 0x30303).wrapping_add(p[0] & 0x30303))
        .wrapping_add(p[3] & 0x30303)
        .wrapping_add(2)
        & 0xc0c0c;
    lo.wrapping_add(hi) >> 2
}

/// Builds a 4-point antialiased image: a new ARGB8888 buffer the size of `src[0]`'s area. When all sources lock, each pixel is the rounded mean of the four sources' pixels per byte, with alpha dropped: `((sum(p & 0x30303) + 2 & 0xc0c0c) + sum(p & 0xfcfcfc)) >> 2`. If the buffer's Init fails, this returns null. If a lock fails, the averaging is skipped and the buffer is still returned.
pub fn make_4pt_antialiased_image(
    src: &[Rc<dyn graphic::buffer::BufferInterface>; 4],
) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let area = src[0].get_buffer_area();
    let w = area.right.wrapping_sub(area.left);
    let h = area.bottom.wrapping_sub(area.top);
    let out = gs_create_buffer()?;
    if !out.init(w.cast_unsigned(), h.cast_unsigned(), graphic::color_type::BufferColorType::new(9, 32)) {
        return None;
    }
    // Sources whose area differs from the first one's would be read outside their surfaces.
    let same_size = src[1..].iter().all(|b| {
        let a = b.get_buffer_area();
        a.right.wrapping_sub(a.left) == w && a.bottom.wrapping_sub(a.top) == h
    });
    if same_size && out.lock(LOCK_WRITE_ALL) {
        if src[0].lock(LOCK_READ) {
            if src[1].lock(LOCK_READ) {
                if src[2].lock(LOCK_READ) {
                    if src[3].lock(LOCK_READ) {
                        let mut d = out.get_color_surface_bits();
                        let mut s: [*mut u8; 4] = std::array::from_fn(|i| src[i].get_color_surface_bits());
                        let ds = out.get_color_surface_stride().wrap::<isize>();
                        let ss: [isize; 4] = std::array::from_fn(|i| src[i].get_color_surface_stride().wrap::<isize>());
                        for _y in 0..h {
                            let row_bytes = (w.max(0) as usize) * 4;
                            // SAFETY: the locked surfaces span the area's rows at their stride, as the original
                            // assumes, so each source row holds `row_bytes` readable bytes; the four sources are
                            // distinct locked buffers, none of which is the destination.
                            let src_rows: [&[u8]; 4] =
                                std::array::from_fn(|i| unsafe { std::slice::from_raw_parts(s[i], row_bytes) });
                            // SAFETY: the locked destination spans the area's rows at its stride (as above) and
                            // is a different buffer from every source row.
                            let dst_row = unsafe { std::slice::from_raw_parts_mut(d, row_bytes) };
                            for (x, dst_px) in dst_row.chunks_exact_mut(4).enumerate() {
                                let p: [u32; 4] = std::array::from_fn(|i| {
                                    let b = &src_rows[i][x * 4..x * 4 + 4];
                                    u32::from_ne_bytes([b[0], b[1], b[2], b[3]])
                                });
                                dst_px.copy_from_slice(&average_4_pixels(p).to_ne_bytes());
                            }
                            d = d.wrapping_offset(ds);
                            for i in 0..4 {
                                s[i] = s[i].wrapping_offset(ss[i]);
                            }
                        }
                        src[3].unlock(LOCK_READ);
                    }
                    src[2].unlock(LOCK_READ);
                }
                src[1].unlock(LOCK_READ);
            }
            src[0].unlock(LOCK_READ);
        }
        out.unlock(LOCK_WRITE_ALL);
    }
    Some(out)
}

/// Crops `src` to the given rect. A rect equal to the buffer's whole area returns the buffer itself, with an added reference. Otherwise a new buffer of the rect's size is created with the same colour type (its bit depth taken from the type table). The rect is blitted into it at the buffer area with no clip, under a 0x8010 write lock. If the Init or the lock fails, the new buffer is released and null is returned.
pub fn crop_image(
    src: &Rc<dyn graphic::buffer::BufferInterface>,
    rect: &framework::math::Rect,
) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let _ = src.get_buffer_area();
    let area = src.get_buffer_area();
    if rect.left == area.left && rect.top == area.top && rect.right == area.right && rect.bottom == area.bottom {
        return Some(src.clone());
    }
    let out = gs_create_buffer()?;
    let w = rect.right.wrapping_sub(rect.left);
    let h = rect.bottom.wrapping_sub(rect.top);
    let ct = graphic::color_type::BufferColorType::of(src.get_color_type().color_type);
    if out.init(w.cast_unsigned(), h.cast_unsigned(), ct) && out.lock(LOCK_WRITE) {
        let dst = out.get_buffer_area();
        out.blt(&**src, rect, &dst, None);
        out.unlock(LOCK_WRITE);
        return Some(out);
    }
    None
}

/// One vertex of eGDVertexFormat 1 as `RenderRegionBorderMasks` fills it (16 B: position, then
/// the ARGB colour). Cells, so the array handed to `SetVertexBuffer` stays valid while the loop
/// rewrites it, as the original's stack array does.
#[repr(C)]
#[derive(Default)]
pub struct BorderVertex {
    pub x: Cell<f32>,
    pub y: Cell<f32>,
    pub z: Cell<f32>,
    pub color: Cell<u32>,
}

impl BorderVertex {
    fn set(&self, x: f32, y: f32, z: f32) {
        self.x.set(x);
        self.y.set(y);
        self.z.set(z);
    }
}

/// What `RenderRegionBorderMasks` uses of the `DrawContext`: its graphics driver (read again
/// before each call, `gd_*`) and the non-virtual `DrawContext` methods. Seam: the av_scene3d
/// `DrawContext` does not have most of these yet (see its impl below), and the test plugs in a
/// double through [`render_region_border_masks_dc`].
pub trait RegionBorderDrawContext {
    /// Sets the graphics driver's colour mask.
    fn gd_color_mask(&self, on: bool);
    /// Sets the graphics driver's clear colour (r, g, b, a).
    fn gd_clear_color(&self, r: f32, g: f32, b: f32, a: f32);
    /// Clears the buffers selected by `mask`.
    fn gd_clear(&self, mask: u32);
    /// Selects which matrix stack subsequent matrix calls act on.
    fn gd_matrix_mode(&self, target: u32);
    /// Resets the current matrix to identity.
    fn gd_load_identity(&self);
    /// Disables the given driver state.
    fn gd_disable(&self, state: u32);
    /// Resets the render state to the defaults.
    fn set_default_render_state_unilaterally(&self);
    /// Applies the given packed render state.
    fn set_render_state(&self, state: &::av_scene3d::packed_render_state::PackedRenderStateBits);
    /// Sets the model transform matrix.
    fn set_model_transform(&self, m: &[f32; 16]);
    /// Stores the vertex pointer without copying. Draws read the vertices at the time they are issued.
    fn set_vertex_buffer(&self, format: u32, count: u32, vertices: *const BorderVertex);
    /// Marks the model-view transform as changed.
    fn set_model_view_transform_changed(&self);
    /// Draws `count` primitives of the given type, starting at `first`.
    fn draw_prims(&self, prim: u32, first: i32, count: i32);
    /// Resets the model-view transform to its default.
    fn reset_model_view_transform(&self);
    /// Sets the depth offset.
    fn set_depth_offset(&self, offset: i32);
    /// Draws primitives using the given indices.
    fn draw_prims_indexed(&self, prim: u32, count: i32, indices: &[u16; 6]);
}

impl RegionBorderDrawContext for ::av_scene3d::draw_context::DrawContext {
    fn gd_color_mask(&self, on: bool) {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (not checked)").color_mask(on);
    }
    fn gd_clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (not checked)").clear_color(r, g, b, a);
    }
    fn gd_clear(&self, mask: u32) {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (not checked)").clear(mask);
    }
    fn gd_matrix_mode(&self, target: u32) {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (not checked)").matrix_mode(target);
    }
    fn gd_load_identity(&self) {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (not checked)").load_identity();
    }
    fn gd_disable(&self, state: u32) {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (not checked)").disable(state);
    }
    /// Resets the render state to the defaults.
    fn set_default_render_state_unilaterally(&self) {
        ::av_scene3d::draw_context::DrawContext::set_default_render_state_unilaterally(self);
    }
    fn set_render_state(&self, state: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, state);
    }
    /// Sets the model transform; `m` is row-major.
    fn set_model_transform(&self, m: &[f32; 16]) {
        let mut x = av_iface::types::Matrix4::default();
        for (i, row) in x.m.iter_mut().enumerate() {
            row.copy_from_slice(&m[4 * i..4 * i + 4]);
        }
        ::av_scene3d::draw_context::DrawContext::set_model_transform_matrix(self, &x);
    }
    /// Sets the vertex buffer for subsequent draws.
    fn set_vertex_buffer(&self, format: u32, count: u32, vertices: *const BorderVertex) {
        // SAFETY: the caller keeps the vertices alive through the draws that follow.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(self, format, count, vertices.cast::<u8>())
        }
    }
    /// Marks the model-view transform as changed.
    fn set_model_view_transform_changed(&self) {
        ::av_scene3d::draw_context::DrawContext::set_model_view_transform_changed(self);
    }
    /// Draws `count` primitives of the given type, starting at `first`.
    fn draw_prims(&self, prim: u32, first: i32, count: i32) {
        ::av_scene3d::draw_context::DrawContext::draw_prims(self, prim, first, count);
    }
    /// Resets the model-view transform to its default.
    fn reset_model_view_transform(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Sets the depth offset.
    fn set_depth_offset(&self, offset: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, offset);
    }
    /// Draws primitives using the given indices.
    fn draw_prims_indexed(&self, prim: u32, count: i32, indices: &[u16; 6]) {
        ::av_scene3d::draw_context::DrawContext::draw_prims_indexed(self, prim, count, indices);
    }
}

/// Border colours, indexed by a cell's distance from the city edge: 0 is white, 1 is 0xffffff00. Set once, on first use.
pub const BORDER_COLORS: [u32; 2] = [0xffff_ffff, 0xffff_ff00];
/// Index patterns for the normal and flipped quad triangulations.
pub const NORMAL_INDICES: [u16; 6] = [0, 2, 3, 0, 3, 1];
pub const FLIPPED_INDICES: [u16; 6] = [0, 2, 1, 1, 2, 3];
/// Depth of the full-screen quad, as f32 bits 0x3f7a43f4.
const BORDER_QUAD_Z: u32 = 0x3f7a_43f4;

/// Renders the region border masks using the current renderer, city and terrain. See [`render_region_border_masks_with`].
pub fn render_region_border_masks() {
    let r = ctx().renderer();
    let r = r.clone();
    let city = ctx().city();
    let terrain = ctx().terrain();
    render_region_border_masks_with(&*r, &*city, &*terrain);
}

/// Renders the border masks for the region view. Gets the draw context and the city's cell counts and cell sizes. Sets a render state packed from (1,0,1,0,1, 0,1,3,1,1,-1,-1.0,-1,-1) over a zeroed state. Enables the colour mask, clears colour to (0,0,1,1) and clears with mask 0x4000. Sets an identity model transform, and a 4-vertex buffer (format 1) with zero colours and identity matrices. Disables state 4 and draws a full-screen quad at depth 0x3f7a43f4 from index 0 over four vertices. Sets the 3D camera view, applies the default state, resets the model-view transform, and sets depth offset 12. Then, for each cell (x outer, z inner) whose distance from the city edge, min(nx-1-x, nz-1-z, x, z), is below 2, draws a quad of its four corners at height max(sea level, altitude at vertex) in that distance's colour. The quad uses six indices chosen by whether the cell's triangulation is flipped. Finally sets the UI camera view, including for an empty city.
pub fn render_region_border_masks_with(
    r: &dyn Render3DInterface,
    city: &dyn CityInterface,
    terrain: &dyn TerrainInterface,
) {
    let dc = r.get_draw_context().expect("GetDrawContext (not checked)");
    render_region_border_masks_dc(r, &*dc, city, terrain);
}

/// [`render_region_border_masks_with`] after getting the draw context, over the context's
/// [`RegionBorderDrawContext`] view.
pub fn render_region_border_masks_dc(
    r: &dyn Render3DInterface,
    dc: &dyn RegionBorderDrawContext,
    city: &dyn CityInterface,
    terrain: &dyn TerrainInterface,
) {
    use ::av_scene3d::packed_render_state::PackedRenderStateBits;
    let nx = city.cell_count_x();
    let nz = city.cell_count_z();
    let cwx = city.cell_width_x();
    let cwz = city.cell_width_z();
    let mut state = PackedRenderStateBits { state: 0, mask: 0 };
    state.pack_render_state(true, false, true, false, true, 0, true, 3, 1, 1, -1, -1.0, -1, -1);
    dc.gd_color_mask(true);
    dc.gd_clear_color(0.0, 0.0, 1.0, 1.0);
    dc.gd_clear(0x4000);
    dc.set_default_render_state_unilaterally();
    dc.set_render_state(&state);
    let identity: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    dc.set_model_transform(&identity);
    let v: [BorderVertex; 4] = Default::default();
    dc.set_vertex_buffer(1, 4, v.as_ptr());
    dc.set_model_view_transform_changed();
    for p in &v {
        p.color.set(0);
    }
    dc.gd_matrix_mode(1);
    dc.gd_load_identity();
    dc.gd_matrix_mode(0);
    dc.gd_load_identity();
    dc.gd_disable(4);
    let qz = f32::from_bits(BORDER_QUAD_Z);
    v[0].set(-1.0, -1.0, qz);
    v[1].set(1.0, -1.0, qz);
    v[2].set(-1.0, 1.0, qz);
    v[3].set(1.0, 1.0, qz);
    dc.draw_prims(1, 0, 4);
    r.set_3d_camera_view();
    dc.set_default_render_state_unilaterally();
    dc.reset_model_view_transform();
    dc.set_depth_offset(12);
    let base = cvttss2si(terrain.get_sea_level());
    let height = |x: i32, z: i32| base.max(cvttss2si(terrain.get_altitude_at_vertex(x, z))).to_f32_lossy();
    if nx > 0 {
        let mut x = 0i32;
        loop {
            if nz > 0 {
                let x0 = x.to_f32_lossy() * cwx;
                let x1 = (x + 1).to_f32_lossy() * cwx;
                let mut z = 0i32;
                loop {
                    // Computes the distance to the city edge: the signed minimum of nz-1-z and nx-1-x, and the minimum of z and x (unsigned), then the smaller of those two as signed values.
                    let a = (nz - 1 - z).min(nx - 1 - x);
                    let b = (z.cast_unsigned()).min(x.cast_unsigned()).cast_signed();
                    let d = a.min(b);
                    if d < 2 {
                        let c = BORDER_COLORS[d.wrap::<usize>()];
                        for p in &v {
                            p.color.set(c);
                        }
                        let z0 = z.to_f32_lossy() * cwz;
                        let z1 = (z + 1).to_f32_lossy() * cwz;
                        v[0].x.set(x0);
                        v[0].y.set(height(x, z));
                        v[0].z.set(z0);
                        v[1].x.set(x0);
                        v[1].y.set(height(x, z + 1));
                        v[1].z.set(z1);
                        v[2].x.set(x1);
                        v[2].y.set(height(x + 1, z));
                        v[2].z.set(z0);
                        v[3].x.set(x1);
                        v[3].y.set(height(x + 1, z + 1));
                        v[3].z.set(z1);
                        let flipped = terrain.is_triangulation_flipped(x.cast_unsigned(), z.cast_unsigned());
                        dc.draw_prims_indexed(0, 6, if flipped { &FLIPPED_INDICES } else { &NORMAL_INDICES });
                    }
                    z += 1;
                    if z == nz {
                        break;
                    }
                }
            }
            x += 1;
            if x == nx {
                break;
            }
        }
    }
    r.set_ui_camera_view();
}

/// The size type of a city wider than 256 cells.
pub const GIANT_SIZE_TYPE: i32 = 3;

/// Snapshot pixel widths for each city size type; the giant city's is twice the large city's, as its cells are.
pub const K_SNAPSHOT_PIXEL_WIDTHS: [u32; 4] = [128, 256, 512, 1024];
/// Pixel bottom heights for the snapshot, indexed by city size type.
pub const K_SNAPSHOT_PIXEL_BOTTOM_HEIGHTS: [i32; 4] = [32, 64, 128, 256];
/// Pixels kept above a giant city's diamond for its tallest buildings: the room the large city has on a 768 px
/// tall view (half the view less its 128 px top half).
pub const SNAPSHOT_GIANT_TOP_HEADROOM: i32 = 256;

/// The snapshot width and bottom height of a city. The three original size types use the tables unchanged; a
/// giant city (class 3, or more than 256 cells on a side) is as wide as its cells on both axes, at least the
/// 512x512 city's width, with a bottom a quarter of the width.
pub fn snapshot_pixel_dimensions(size_type: usize, cells_x: u32, cells_z: u32) -> (u32, i32) {
    let giant = size_type >= GIANT_SIZE_TYPE.cast_unsigned() as usize || cells_x > 256 || cells_z > 256;
    if !giant {
        return (K_SNAPSHOT_PIXEL_WIDTHS[size_type], K_SNAPSHOT_PIXEL_BOTTOM_HEIGHTS[size_type]);
    }
    let width = cells_x.saturating_add(cells_z).max(K_SNAPSHOT_PIXEL_WIDTHS[3]);
    (width, (width / 4).cast_signed())
}

/// A rectangle in the screen coordinates of the view centred on the city; it may reach past the view's edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The thumbnail's capture rectangle on a `view` of the centred city: one pixel wider than the snapshot on each
/// side, from half the view above the centre to the bottom height below it. A giant city keeps at least
/// [`SNAPSHOT_GIANT_TOP_HEADROOM`] above its diamond's top half (as tall as its bottom), starting above the view
/// when the view is short.
pub fn snapshot_capture_rect(view: (i32, i32), snap_w: u32, bottom_h: i32, giant: bool) -> SnapshotRect {
    let (vw, vh) = view;
    let half = (snap_w >> 1).cast_signed();
    let w2 = vw / 2;
    let right = half.wrapping_add(w2).wrapping_add(1);
    let x = w2.wrapping_sub(half).wrapping_sub(1);
    let above = if giant { (vh / 2).max(bottom_h.saturating_add(SNAPSHOT_GIANT_TOP_HEADROOM)) } else { vh / 2 };
    SnapshotRect { x, y: vh / 2 - above, w: right.wrapping_sub(x), h: above.wrapping_add(bottom_h) }
}

/// One snapshot of a capture: the camera panned by `pan` screen pixels (right, down), the screen rectangle
/// (`x`, `y`, `w`, `h`) read, and written at `dst` in the capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotTile {
    pub pan: (i32, i32),
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dst: (i32, i32),
}

/// The snapshots that capture `r` on a `view`. A rectangle inside the view is one snapshot of itself without a
/// pan (the original's). Otherwise it is cut into view-sized tiles, each panning the camera so the tile's top
/// left is the screen's, which together cover every pixel of `r` once.
pub fn snapshot_tiles(r: SnapshotRect, view: (i32, i32)) -> Vec<SnapshotTile> {
    let (vw, vh) = (view.0.max(1), view.1.max(1));
    if r.x >= 0 && r.y >= 0 && r.x.saturating_add(r.w) <= vw && r.y.saturating_add(r.h) <= vh {
        return vec![SnapshotTile { pan: (0, 0), x: r.x, y: r.y, w: r.w, h: r.h, dst: (0, 0) }];
    }
    let mut tiles = Vec::new();
    let mut dy = 0;
    while dy < r.h {
        let h = (r.h - dy).min(vh);
        let mut dx = 0;
        while dx < r.w {
            let w = (r.w - dx).min(vw);
            tiles.push(SnapshotTile { pan: (r.x + dx, r.y + dy), x: 0, y: 0, w, h, dst: (dx, dy) });
            dx += w;
        }
        dy += h;
    }
    tiles
}

/// The four subpixel bias offsets (x, y) used for antialiasing, stored as bit patterns (±1/6, ±1/3).
pub const FSAA_OFFSETS: [[u32; 2]; 4] =
    [[0x3e2a_aaab, 0x3eaa_aaab], [0x3eaa_aaab, 0xbe2a_aaab], [0xbe2a_aaab, 0xbeaa_aaab], [0xbeaa_aaab, 0x3e2a_aaab]];
/// Message sent before the snapshot setup; the message after it marks the end.
pub const MSG_REGION_THUMBNAIL_BEGIN: u32 = <msg::RegionThumbnailBegin as MessageId>::ID;
pub const MSG_REGION_THUMBNAIL_END: u32 = <msg::RegionThumbnailEnd as MessageId>::ID;

/// Camera control reads for the thumbnail: zoom and rotation, the view target, and the custom magnification.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RegionThumbnailCamera {
    pub zoom: i32,
    pub rotation: i32,
    pub target: [f32; 3],
    pub magnification: f32,
}

/// The non-virtual calls made by the thumbnail writer, so a test can record them in order.
/// The production implementation is [`SlRegionThumbnailHooks`].
pub trait RegionThumbnailHooks {
    /// Pauses or resumes the game.
    fn game_pause(&self, pause: bool);
    /// The fields of the CameraControlImpl `GetCameraControl` returned (see [`RegionThumbnailCamera`]).
    fn camera(&self, cc: Option<&Rc<CameraControlImpl>>) -> RegionThumbnailCamera;
    /// Sets the camera's custom magnification.
    fn set_custom_magnification(&self, cc: Option<&Rc<CameraControlImpl>>, m: f32);
    /// Sets the camera's view target position from a 3-component vector.
    fn set_view_target_position(&self, cc: Option<&Rc<CameraControlImpl>>, p: &[f32; 3]);
    /// Exists only in Avenue: sets the view target to `base` moved so the view shifts by `pan` screen pixels
    /// (right, down), for a thumbnail captured in tiles ([`snapshot_tiles`]).
    fn pan_view_target(&self, cc: Option<&Rc<CameraControlImpl>>, base: &[f32; 3], pan: (i32, i32));
    /// Captures the given rectangle as a buffer.
    fn take_snapshot(&self, x: i32, y: i32, w: u32, h: u32) -> Option<Rc<dyn graphic::buffer::BufferInterface>>;
    /// Renders the region border masks.
    fn render_region_border_masks(&self);
    /// Exists only in Avenue (owner decision 2026-11-20): the thumbnail's draws and snapshots in
    /// `f` at scale 1 when the player's frame is at a Retina scale, so the thumbnail saved is the
    /// original's (`av_lib::utility::sc4_snapshot_scope`). Without a render scale, `f` runs.
    fn snapshot_scope(&self, f: &mut dyn FnMut()) {
        f();
    }
    /// Writes the thumbnail images (four buffers) to the segment.
    fn write_thumbnails(
        &self,
        seg: &Rc<dyn PersistDBSegment>,
        b: [Option<&Rc<dyn graphic::buffer::BufferInterface>>; 4],
    ) -> bool;
    /// Writes the default thumbnail for the segment.
    fn write_default(&self, seg: &Rc<dyn PersistDBSegment>) -> bool;
}

/// The callees themselves (the ports in this file and in av_lib, the camera control of avenue).
pub struct SlRegionThumbnailHooks;

impl SlRegionThumbnailHooks {
    fn cc(cc: Option<&Rc<CameraControlImpl>>) -> Rc<::av_render::camera_control::CameraControlImpl> {
        cc.and_then(::av_render::camera_control::CameraControlImpl::concrete)
            .expect("cSC43DRender::GetCameraControl (not checked) is a cSC4CameraControl")
    }
}

impl RegionThumbnailHooks for SlRegionThumbnailHooks {
    fn game_pause(&self, pause: bool) {
        ::av_lib::utility::pause_game(pause, true, true, true, true, &::av_lib::utility::UtilityServices::default());
    }
    fn camera(&self, cc: Option<&Rc<CameraControlImpl>>) -> RegionThumbnailCamera {
        let c = Self::cc(cc);
        RegionThumbnailCamera {
            zoom: c.zoom.get(),
            rotation: c.rotation.get(),
            target: c.view_target_position.get(),
            magnification: c.get_custom_magnification(),
        }
    }
    fn set_custom_magnification(&self, cc: Option<&Rc<CameraControlImpl>>, m: f32) {
        Self::cc(cc).set_custom_magnification(m);
    }
    fn set_view_target_position(&self, cc: Option<&Rc<CameraControlImpl>>, p: &[f32; 3]) {
        Self::cc(cc).set_view_target_position(&Vector3 { x: p[0], y: p[1], z: p[2] });
    }
    /// The view moves on the camera plane (screen right is +x, screen down is -y) by the zoom's metres per pixel
    /// times the view transform's scale per pixel, so the orthographic view is translated without other change.
    fn pan_view_target(&self, cc: Option<&Rc<CameraControlImpl>>, base: &[f32; 3], pan: (i32, i32)) {
        let c = Self::cc(cc);
        let base = Vector3 { x: base[0], y: base[1], z: base[2] };
        if pan == (0, 0) {
            c.set_view_target_position(&base);
            return;
        }
        let camera = c.camera.borrow().clone().expect("the thumbnail's camera control has a camera");
        let raw_scale = camera.view_xform().1;
        let scale = if raw_scale.is_finite() && raw_scale > 0.0 { raw_scale } else { 1.0 };
        let per_pixel = c.meters_per_pixel.get() * scale;
        let plane = Vector2 { x: pan.0.to_f32_lossy() * per_pixel, y: -pan.1.to_f32_lossy() * per_pixel };
        let (mut origin, mut moved) = (Vector3 { x: 0.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 0.0 });
        c.convert_camera_plane_point_to_world_point(&Vector2 { x: 0.0, y: 0.0 }, &mut origin);
        c.convert_camera_plane_point_to_world_point(&plane, &mut moved);
        c.set_view_target_position(&Vector3 {
            x: base.x + (moved.x - origin.x),
            y: base.y + (moved.y - origin.y),
            z: base.z + (moved.z - origin.z),
        });
    }
    fn take_snapshot(&self, x: i32, y: i32, w: u32, h: u32) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
        ::av_lib::utility::take_snapshot(x, y, w, h)
    }
    fn render_region_border_masks(&self) {
        render_region_border_masks();
    }
    fn snapshot_scope(&self, f: &mut dyn FnMut()) {
        ::av_lib::utility::snapshot_scope(f);
    }
    fn write_thumbnails(
        &self,
        seg: &Rc<dyn PersistDBSegment>,
        b: [Option<&Rc<dyn graphic::buffer::BufferInterface>>; 4],
    ) -> bool {
        write_city_region_view_thumbnails(&**seg, b[0], b[1], b[2], b[3])
    }
    fn write_default(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
        write_default_city_region_view_thumbnail(&**seg)
    }
}

/// The SL globals `WriteCityRegionViewThumbnail` reads at its start (none is null-checked).
pub struct RegionThumbnailEnv<'a> {
    /// `SL::spSC4`.
    pub app: &'a dyn ApplicationInterface,
    /// `SL::spCity`.
    pub city: &'a dyn CityInterface,
    /// The 3D view; its view manager is looked up on every call.
    pub view3d: &'a dyn View3DWinInterface,
    /// The view's width and height, read as plain fields.
    pub view_size: (i32, i32),
    /// `SL::spRenderer`.
    pub renderer: &'a dyn Render3DInterface,
    /// `SL::spRenderProperties`.
    pub render_properties: &'a dyn RenderPropertiesInterface,
    /// The terrain. Its view is fetched through the terrain view accessor.
    pub terrain: &'a dyn TerrainInterface,
    /// `SL::spMS2`.
    pub ms2: &'a dyn MessageServer2Interface,
    pub hooks: &'a dyn RegionThumbnailHooks,
}

/// Renders the region view images through the 3D view using the SL globals; see [`write_city_region_view_thumbnail_with`].
/// None of the globals is null-checked, so a missing one panics via `expect`.
/// The view utilities are a `dyn Any` holding an [`ViewUtilities`], bare or in a `RefCell`; its fields for width and height are read.
/// The renderer holds an `Rc<dyn Render3DInterface>`, and the message server is accessed as [`sl_ms2`].
pub fn write_city_region_view_thumbnail(seg: &Rc<dyn PersistDBSegment>) -> bool {
    let app = ctx().sc4();
    let city = ctx().city();
    let view3d = ctx().view3d();
    let vu = ctx().view_utilities();
    let view_size = vu.view_size();
    let renderer = ctx().renderer();
    let render_properties = ctx().render_properties();
    let terrain = ctx().terrain();
    let ms2 = sl_ms2().expect("SL::spMS2 null (the original crashes)");
    let hooks = SlRegionThumbnailHooks;
    let env = RegionThumbnailEnv {
        app: &*app,
        city: &*city,
        view3d: &*view3d,
        view_size,
        renderer: &*renderer,
        render_properties: &*render_properties,
        terrain: &*terrain,
        ms2: &*ms2,
        hooks: &hooks,
    };
    write_city_region_view_thumbnail_with(seg, &env)
}

/// Renders the region view thumbnails over the camera and view objects. Increments the reentrancy counter, then reads the camera control, lighting manager and terrain view.
/// Pauses the game and pumps messages. Saves the camera zoom and rotation, view level and filter, view target, custom magnification, background picture (with a reference taken), time of day and water glare, then sets render property 28 on, time of day to 12.0, and pushes view 0.
/// A cleared 64x64 ARGB8888 buffer becomes the background picture; if creating or initialising it fails, the default thumbnail is written instead and the result is false.
/// Then sends the begin message, sets zoom and rotation to 0, sets the level to {1} with a new realistic occupant filter, and sends the end message. Sets the view target to (SizeX/2, 0, SizeZ/2) and magnification 0.25.
/// The snapshot rectangle comes from the view and city size tables. Four antialiasing passes each set a bias, force a full redraw, draw, take a snapshot, render border masks and snapshot again; then push view 243 and run four more, and pop view 243. A failed snapshot stops with bias 0, and the view is popped only if the second group started.
/// With all 16 snapshots, four antialiased images are built; the first is scanned for opaque pixels. A bounds top other than 0 crops all four to (0, top, snapshot right + 1, bottom), the last two only if both exist. The thumbnails are written, and if that fails the default is written instead.
/// Finally pops view 0, pumps messages, forces a full redraw, draws, and unpauses. Returns true on success.
pub fn write_city_region_view_thumbnail_with(seg: &Rc<dyn PersistDBSegment>, env: &RegionThumbnailEnv) -> bool {
    type Buf = Rc<dyn graphic::buffer::BufferInterface>;
    // Saved thumbnails must look as the original's whatever the horizon mod draws on screen.
    let _thumb_scope = framework::extension::render_scope::ThumbnailScope::enter();
    THREAD_STATE.with(|tls| tls.thumbnail_reentrancy.set(tls.thumbnail_reentrancy.get().wrapping_add(1)));
    let (app, city, view3d, r, hooks) = (env.app, env.city, env.view3d, env.renderer, env.hooks);
    let cc = r.get_camera_control();
    let lighting = r.get_lighting_manager().expect("GetLightingManager (not checked)");
    let tv = env.terrain.get_view().expect("SL::TerrainView (not checked)");
    let view_manager = || view3d.get_view_manager().expect("SL::ViewManager (not checked)");
    hooks.game_pause(true);
    app.run_message_server2_pump(20, 100, 0xffff_ffff);
    let cam = hooks.camera(cc.as_ref());
    let mut level_info = av_iface::ViewLevelInfo { level: 0, reserved: 0 };
    view3d.get_current_view_level_info(&mut level_info);
    let filter_info: Option<Rc<ViewFilterInformation>> = view3d.get_current_view_filter_info();
    let mut bg_flag = false;
    let bg = r.get_background_picture(Some(&mut bg_flag));
    let time_of_day = lighting.get_time_of_day();
    let glare = tv.is_water_glare_enabled();
    tv.set_water_glare_status(false);
    env.render_properties.set_bool_value(28, true);
    lighting.set_time_of_day(12.0);
    view_manager().push_view(0);

    // The 64x64 transparent background picture.
    let mut ok = match gs_create_buffer() {
        Some(b) if b.init(64, 64, graphic::color_type::BufferColorType::new(9, 32)) => {
            if b.lock(0x8001) {
                b.fill_all(0, None);
                b.unlock(0x8001);
            }
            r.set_background_picture(Some(&b), false);
            true
        }
        _ => false,
    };

    if ok {
        // Creates the realistic occupant filter and the level {1} used with the begin and end messages.
        let filter: Rc<dyn OccupantFilterInterface> =
            ::av_lib::occupant_filter::RealisticOccupantFilter::default().into_rc();
        // The filter info is the filter itself (av_iface::ViewFilterInformation).
        let new_filter_info: Option<Rc<ViewFilterInformation>> = Some(filter);
        // The original's level info is {1, stack bytes}; only +0 is read.
        let mut new_level = av_iface::ViewLevelInfo { level: 1, reserved: 0 };
        env.ms2.send(&msg::RegionThumbnailBegin {});
        view3d.set_zoom_and_rotation(0, 0);
        app.run_message_server2_pump(20, 100, 0xffff_ffff);
        view3d.set_current_view_level_info(&mut new_level);
        app.run_message_server2_pump(20, 100, 0xffff_ffff);
        view3d.set_current_view_filter_info(new_filter_info.as_ref());
        app.run_message_server2_pump(20, 100, 0xffff_ffff);
        env.ms2.send(&msg::RegionThumbnailEnd {});
        drop(new_filter_info);
        let sx = city.size_x();
        let sz = city.size_z();
        let target = [sx * 0.5, 0.0, sz * 0.5];
        hooks.set_custom_magnification(cc.as_ref(), 0.25);
        hooks.set_view_target_position(cc.as_ref(), &target);
        app.run_message_server2_pump(20, 100, 0xffff_ffff);

        // The snapshot rectangle by city size type; a giant city's comes from its cells, and one that does not fit
        // the view is captured in tiles.
        let t = city.get_city_size_type().cast_unsigned() as usize;
        let (cells_x, cells_z) = ((sx / 16.0).round() as u32, (sz / 16.0).round() as u32);
        let (snap_w, bottom_h) = snapshot_pixel_dimensions(t, cells_x, cells_z);
        let giant = snap_w > K_SNAPSHOT_PIXEL_WIDTHS[2];
        let rect = snapshot_capture_rect(env.view_size, snap_w, bottom_h, giant);
        let tiles = snapshot_tiles(rect, env.view_size);
        let h = rect.h;
        // One unpanned tile is the original's direct snapshot; tiles are stitched into a buffer of the rectangle.
        let direct = matches!(tiles.as_slice(), [only] if only.pan == (0, 0));
        let snapshot = || hooks.take_snapshot(rect.x, rect.y, rect.w.cast_unsigned(), rect.h.cast_unsigned());
        let new_capture = || -> Option<Buf> {
            let b = gs_create_buffer()?;
            let color = graphic::color_type::BufferColorType::new(9, 32);
            if !b.init(rect.w.cast_unsigned(), rect.h.cast_unsigned(), color) {
                return None;
            }
            Some(b)
        };
        let blit = |dst: &Option<Buf>, src: &Buf, tile: &SnapshotTile| -> bool {
            let Some(dst) = dst else { return false };
            let from = framework::math::Rect { left: 0, top: 0, right: tile.w, bottom: tile.h };
            let to = framework::math::Rect {
                left: tile.dst.0,
                top: tile.dst.1,
                right: tile.dst.0 + tile.w,
                bottom: tile.dst.1 + tile.h,
            };
            dst.blt(&**src, &from, &to, None)
        };

        let mut img1: [Option<Buf>; 4] = Default::default();
        let mut mask1: [Option<Buf>; 4] = Default::default();
        let mut img2: [Option<Buf>; 4] = Default::default();
        let mut mask2: [Option<Buf>; 4] = Default::default();
        let pass = |imgs: &mut [Option<Buf>; 4], masks: &mut [Option<Buf>; 4]| -> bool {
            for i in 0..4 {
                r.set_subpixel_image_bias(f32::from_bits(FSAA_OFFSETS[i][0]), f32::from_bits(FSAA_OFFSETS[i][1]));
                if direct {
                    r.force_full_redraw();
                    r.draw();
                    imgs[i] = snapshot();
                    if imgs[i].is_none() {
                        return false;
                    }
                    hooks.render_region_border_masks();
                    masks[i] = snapshot();
                    if masks[i].is_none() {
                        return false;
                    }
                    continue;
                }
                imgs[i] = new_capture();
                masks[i] = new_capture();
                if imgs[i].is_none() || masks[i].is_none() {
                    return false;
                }
                let mut tiled = true;
                for tile in &tiles {
                    hooks.pan_view_target(cc.as_ref(), &target, tile.pan);
                    r.force_full_redraw();
                    r.draw();
                    let (tw, th) = (tile.w.cast_unsigned(), tile.h.cast_unsigned());
                    let img = hooks.take_snapshot(tile.x, tile.y, tw, th);
                    let drawn = img.is_some_and(|img| blit(&imgs[i], &img, tile));
                    hooks.render_region_border_masks();
                    let mask = hooks.take_snapshot(tile.x, tile.y, tw, th);
                    if !drawn || !mask.is_some_and(|mask| blit(&masks[i], &mask, tile)) {
                        tiled = false;
                        break;
                    }
                }
                hooks.pan_view_target(cc.as_ref(), &target, (0, 0));
                if !tiled {
                    return false;
                }
            }
            true
        };
        // Exists only in Avenue (owner decision 2026-11-20): the passes' draws and snapshots run at
        // scale 1 (the original's thumbnail) when the player's frame is at a Retina scale.
        hooks.snapshot_scope(&mut || {
            ok = if pass(&mut img1, &mut mask1) {
                view_manager().push_view(243);
                app.run_message_server2_pump(20, 100, 0xffff_ffff);
                let ok2 = pass(&mut img2, &mut mask2);
                view_manager().pop_view(243);
                r.set_subpixel_image_bias(0.0, 0.0);
                ok2
            } else {
                r.set_subpixel_image_bias(0.0, 0.0);
                false
            };
        });

        if ok {
            // Collects the four antialiased images, panicking if any is missing.
            let all = |a: &[Option<Buf>; 4]| -> [Buf; 4] { std::array::from_fn(|i| a[i].clone().expect("snapshot")) };
            let mut aa_pass = make_4pt_antialiased_image(&all(&img1));
            let mut aa_bias = make_4pt_antialiased_image(&all(&mask1));
            let mut aa_snapshot = make_4pt_antialiased_image(&all(&img2));
            let mut aa_mask = make_4pt_antialiased_image(&all(&mask2));
            ok = match (aa_pass.clone(), aa_bias.is_some()) {
                (Some(p), true) => {
                    let mut b = framework::math::Rect { left: 0, top: 0, right: 0, bottom: 0 };
                    if p.lock(0x8080) {
                        region_thumbnail_opaque_bounds(&*p, &mut b);
                        p.unlock(0x8080);
                        b.left = 0;
                        b.right = rect.w;
                        b.bottom = h;
                        if b.top != 0 {
                            let crop = |v: &mut Option<Buf>| -> Option<Buf> {
                                let cur = v.clone().expect("cropped image");
                                let c = crop_image(&cur, &b);
                                if let Some(c) = &c
                                    && Rc::as_ptr(c).cast::<()>() != Rc::as_ptr(&cur).cast::<()>()
                                {
                                    *v = Some(c.clone());
                                }
                                c
                            };
                            let c85 = crop(&mut aa_pass);
                            let c86 = crop(&mut aa_bias);
                            if aa_snapshot.is_some() && aa_mask.is_some() {
                                let c87 = crop(&mut aa_snapshot);
                                let c89 = crop(&mut aa_mask);
                                drop(c89);
                                drop(c87);
                            }
                            drop(c86);
                            drop(c85);
                        }
                    }
                    hooks.write_thumbnails(
                        seg,
                        [aa_pass.as_ref(), aa_bias.as_ref(), aa_snapshot.as_ref(), aa_mask.as_ref()],
                    )
                }
                _ => false,
            };
            drop(aa_mask.take());
            drop(aa_snapshot.take());
            drop(aa_bias.take());
            drop(aa_pass.take());
        }
        for a in [&mut mask2, &mut img2, &mut mask1, &mut img1] {
            for i in (0..4).rev() {
                drop(a[i].take());
            }
        }
    }
    if !ok {
        hooks.write_default(seg);
    }
    let result = ok;
    // Restores the saved state.
    env.render_properties.set_bool_value(28, false);
    lighting.set_time_of_day(time_of_day);
    tv.set_water_glare_status(glare);
    r.set_background_picture(bg.as_ref(), bg_flag);
    hooks.set_view_target_position(cc.as_ref(), &cam.target);
    hooks.set_custom_magnification(cc.as_ref(), cam.magnification);
    view3d.set_current_view_level_info(&mut level_info);
    view3d.set_current_view_filter_info(filter_info.as_ref());
    drop(filter_info);
    view3d.set_zoom_and_rotation(cam.zoom, cam.rotation);
    view_manager().pop_view(0);
    app.run_message_server2_pump(20, 100, 0xffff_ffff);
    r.force_full_redraw();
    r.draw();
    hooks.game_pause(false);
    THREAD_STATE.with(|tls| tls.thumbnail_reentrancy.set(tls.thumbnail_reentrancy.get().wrapping_sub(1)));
    drop(bg);
    result
}

/// Scans the already-locked buffer row by row and column by column over its area. A pixel with any of its top six bits set in B, G or R (mask 0xfc) is made fully opaque and grows the bounds. The first such pixel sets the bounds to its own 1x1 cell; after that the bounds take the min of left/top and the max of right/bottom.
pub fn region_thumbnail_opaque_bounds(p: &dyn graphic::buffer::BufferInterface, b: &mut framework::math::Rect) {
    let a = p.get_buffer_area();
    let wd = a.right.wrapping_sub(a.left);
    let a = p.get_buffer_area();
    let ht = a.bottom.wrapping_sub(a.top);
    if ht <= 0 {
        return;
    }
    let mut have = false;
    let mut y = 0i32;
    loop {
        let y1 = y.wrapping_add(1);
        if wd > 0 {
            let mut x = 0i32;
            while x != wd {
                let px = p.get_pixel(x.cast_unsigned(), y.cast_unsigned());
                if (px >> 8 | px | px >> 16) & 0xfc == 0 {
                    x += 1;
                    continue;
                }
                p.set_pixel(x.cast_unsigned(), y.cast_unsigned(), px | 0xff00_0000);
                let x1 = x.wrapping_add(1);
                if have {
                    if b.left >= x {
                        b.left = x;
                    }
                    if b.top >= y {
                        b.top = y;
                    }
                    if b.right <= x1 {
                        b.right = x1;
                    }
                    if b.bottom <= y1 {
                        b.bottom = y1;
                    }
                } else {
                    *b = framework::math::Rect { left: x, top: y, right: x1, bottom: y1 };
                    have = true;
                }
                x = x1;
            }
        }
        y = y1;
        if y == ht {
            break;
        }
    }
}

/// Writes the default thumbnail: loads the default image and mask for the city's size type (index not bounds-checked) as ARGB8888 buffers. If both load, writes the thumbnails with them; otherwise returns false.
pub fn write_default_city_region_view_thumbnail(seg: &dyn PersistDBSegment) -> bool {
    // The game has no default art for a giant city: it uses the large city's.
    let t = ctx().city().get_city_size_type().wrap::<usize>().min(K_DEFAULT_THUMBNAIL_ARGB_INSTANCES.len() - 1);
    let key = |i: u32| PersistResourceKey {
        type_id: K_DEFAULT_THUMBNAIL_TYPE,
        group_id: K_DEFAULT_THUMBNAIL_GROUP,
        instance_id: i,
    };
    let image = ::av_lib::sl_buffer::SLBuffer::from_key(&key(K_DEFAULT_THUMBNAIL_ARGB_INSTANCES[t]), 9, false);
    let mask = ::av_lib::sl_buffer::SLBuffer::from_key(&key(K_DEFAULT_THUMBNAIL_MASK_INSTANCES[t]), 9, false);
    match (&image.buffer, &mask.buffer) {
        (Some(a), Some(m)) => write_city_region_view_thumbnails(seg, Some(a), Some(m), None, None),
        _ => false,
    }
}

/// Registers these commands with the command server in order.
pub const INIT_COMMANDS: [(u32, &str); 7] = [
    (0xcbac4b3f, "GetCityName"),
    (1806453568, "SetCityName"),
    (0xebac4b41, "GetMayorName"),
    (0xebac4b42, "SetMayorName"),
    (0xabac4a22, "GetCitySize"),
    (0x8bb5eae9, "GetCityEstablished"),
    (0xabb5eaeb, "SetCityEstablished"),
];
/// Registers the change-city-name cheat (`WhereRUFrom`) and the change-mayor-name cheat (`HelloMyNameIs`) with the cheat code manager.
pub const INIT_CHEATS: [(u32, &str); 2] = [(0xea73fcc2, "WhereRUFrom"), (0xea73fcd8, "HelloMyNameIs")];
/// Message ID for a region view thumbnail request.
pub const MSG_WRITE_REGION_VIEW_THUMBNAIL: u32 = 650523459;
/// Message ID for messages delivered to the cheat code manager.
pub const MSG_CHEAT: u32 = 588130220;
/// Type of the cheat code save record, which uses instance 0 and version 1.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CHEAT_RECORD_TYPE: u32 = -1982219794i32 as u32;
pub const CHEAT_RECORD_GROUP: u32 = 1775876593;
/// Version written to the city stream.
pub const CITY_STREAM_VERSION: u16 = 12;
/// Group and instance of the default city name string.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const DEFAULT_CITY_NAME_STRING: (u32, u32) = (1780686506, -1435268018i32 as u32);
/// Group of the localized city and mayor name string records.
pub const CITY_NAME_STRING_RECORD: u32 = 1789847857;
pub const MAYOR_NAME_STRING_RECORD: u32 = 1789847858;
/// Interface ID used to query the lot manager from the zone developer.
pub const IID_LOT_MANAGER_FROM_ZONE_DEVELOPER: u32 = 1746470333;

/// Creates the object for `clsid` and stores it in the slot (or leaves it null); returns the result of that
/// call.
/// The framework's COM `GetClassObject` plus the object's face for `T`'s interface ID; false without a
/// framework.
/// The reference the interface lookup inside `GetClassObject` took belongs to the member (the original leaves
/// the count at 1): no Release here.
fn gzcom_create<T: framework::object::InterfaceId + ?Sized>(clsid: u32, slot: &Slot<T>) -> bool {
    let Some(fw) = ctx().try_fw() else { return false };
    let obj: Option<Rc<T>> =
        fw.com_ref().get_class_object_rc(clsid, T::IID).and_then(|o| framework::object::role::<T, _>(&o));
    let ok = obj.is_some();
    if ok {
        *slot.borrow_mut() = obj;
    }
    ok
}

/// Adds a notification for this city, then registers each of [`INIT_CHEATS`] in order, creating a temporary string for each; results are ignored.
fn ccm_init(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, city: &City) {
    ccm.add_notification2(&city.as_target(), 0);
    for (id, text) in INIT_CHEATS {
        ccm.register_cheat_code(id, text);
    }
}

/// Clears the cheat code history, then runs the init step (only when `read_flag_4c` is clear) and the write step.
fn ccm_clear_history(ccm: &dyn av_iface::sl::CheatCodeManagerInterface) {
    ccm.clear_cheat_code_history();
}

/// Saves the cheat code data into the record: first queries the size with no buffer, then, if it is non-zero, allocates a zeroed buffer of that size and queries again to fill it.
/// Stores the size as a uint32 field and the bytes as a void field; results are ignored.
fn ccm_write_save_data(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, rec: &dyn PersistDBSerialRecord) {
    let mut n: u32 = 0;
    let mut buf: Vec<u8> = Vec::new();
    ccm.get_cheat_code_save_data(None, &mut n);
    if n == 0 {
        ccm.get_cheat_code_save_data(None, &mut n);
    } else {
        buf.resize(n as usize, 0);
        ccm.get_cheat_code_save_data(Some(&mut buf[..]), &mut n);
    }
    rec.set_field_uint32(n);
    // SetFieldVoid(l72.f0, n): the vector's data with the second n (the vector keeps the first).
    let len = (n as usize).min(buf.len());
    rec.set_field_void(&buf[..len]);
}

/// Loads cheat code data from the record: reads the stored size (result ignored), resizes a zeroed buffer to it, reads the bytes into the buffer, and hands them to the cheat code manager.
fn ccm_read_save_data(ccm: &dyn av_iface::sl::CheatCodeManagerInterface, rec: &dyn PersistDBSerialRecord) {
    let mut n: u32 = 0;
    let mut buf: Vec<u8> = Vec::new();
    rec.get_field_uint32(&mut n);
    buf.resize(n as usize, 0);
    rec.get_field_void(&mut buf[..], n);
    ccm.set_cheat_code_save_data(&buf[..]);
}

/// Registers the command with `id` and `name`, result ignored.
/// The command server is an `Rc<dyn Any>` holding an `Rc<dyn CommandServerReg>` (as
/// [`command_server_unregister`]).
fn command_server_register(cs: &dyn av_iface::sl::CommandServerInterface, id: u32, name: &str) {
    cs.register_command(id, name, None);
}

/// Returns the current language ID from the language manager.
fn lm_language() -> u32 {
    language_manager(" GetLanguage (+0x38)").borrow().get_current_language()
}

/// Reads the obliterated city's segment pointer from the new city specification, as an address where 0 means null.
/// The init step sets a flag when this value is non-zero.
fn new_city_spec_f208(spec: &av_iface::NewCitySpec) -> u64 {
    spec.obliterated_segment.borrow().as_ref().map_or(0, |s| Rc::as_ptr(s).cast::<()>() as u64)
}

/// Builds an auto-save record from an output stream. Both segment fields start null and the version starts at 0xffff.
/// Queries the stream for the DB segment output interface, takes its segment and the persist-segment view of that, stopping with null at the first missing link.
/// Then opens the record with the segment, ignoring the result; without a segment, opening only stores the version.
fn auto_save_record(s: &dyn OStream, t: u32, g: u32, i: u32, v: u16) -> ::av_lib::load_save::AutoSaveRecord {
    let mut rec = ::av_lib::load_save::AutoSaveRecord { segment: None, serial_record: None, version: 0xffff };
    // (the interface lookup's AddRef and the Release after it cancel: the stream's typed accessor)
    let seg = match s.as_db_segment_o_stream() {
        None => None,
        Some(st) => st.get_segment().and_then(|db| db.as_igz_persist_db_segment()),
    };
    rec.open_record(seg.as_ref(), t, g, i, v);
    rec
}

/// Builds an auto-load record from an input stream, with the version at 0xffff.
/// Queries the stream for the DB segment input interface, takes its segment and the persist-segment view of that, stopping at the first missing link.
/// Then opens the record with the segment, ignoring the result.
fn auto_load_record(s: &dyn IStream, t: u32, g: u32, i: u32) -> ::av_lib::load_save::AutoLoadRecord {
    let mut rec = ::av_lib::load_save::AutoLoadRecord { segment: None, serial_record: None, version: 0xffff };
    // (the interface lookup's AddRef and the Release after it cancel: the stream's typed accessor)
    let seg = match s.as_db_segment_i_stream() {
        None => None,
        Some(st) => st.get_segment().and_then(|db| db.as_igz_persist_db_segment()),
    };
    rec.open_record(seg.as_ref(), t, g, i);
    rec
}

/// The thumbnail request message carries a segment (void1) and a string (void3); neither is null-checked, as the city save path registers them.
fn thumbnail_message_args(msg: &MessageRef) -> (Rc<dyn PersistDBSegment>, EngineString) {
    let seg = crate::message_voids::message_segment(&**msg, 1).expect("650523459: null void1 (dereferenced unchecked)");
    let path = crate::message_voids::message_string(&**msg, 3).expect("650523459: null void3 (dereferenced unchecked)");
    (seg, EngineString::from_str(path.as_str()))
}

/// The command messages' input (void1) and output (void2) parameter sets. The command dispatcher message carries them through its command interface. A message without that interface has no parameter sets, so the inputs are null, and `do_command` dereferences them without a check.
#[allow(clippy::type_complexity)]
fn command_param_sets(
    msg: &MessageRef,
) -> (Option<Rc<dyn CommandParameterSetInterface>>, Option<Rc<dyn CommandParameterSetInterface>>) {
    match av_iface::sl::command_message_face(msg) {
        Some(c) => (Some(c.command_parameters()), Some(c.command_output())),
        None => (None, None),
    }
}

/// Constructors for `VariantInterface` values on `VariantCom`. Each one builds a zeroed variant and then calls the matching `SetVal`.
/// Integer constructor: type 7 (sint32), 4 bytes.
fn variant_i32(v: i32) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_sint32(v);
    r.into_rc()
}
/// Boolean variant constructor: type 1.
fn variant_bool(v: bool) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_bool(v);
    r.into_rc()
}
/// String variant constructor. It references the string's characters and length through `RefChar`, the same as `SetValString`.
fn variant_string(v: &EngineString) -> Rc<dyn VariantInterface> {
    let r = ::av_lib::property::VariantCom::new();
    r.set_val_string(v);
    r.into_rc()
}

/// The cheat text, held as a string in the message. The original dereferences a null text pointer
/// when the message carries none; the port panics there.
fn cheat_text(msg: &MessageRef) -> String {
    msg.get_string().expect("cheat message without text (the original crashes)")
}

macro_rules! with_slot {
    ($self:ident, $f:ident, |$c:ident| $body:expr) => {{
        let $c = $self.$f.borrow().clone().expect(concat!(stringify!($f), " null (the original crashes)"));
        $body
    }};
}

impl City {
    /// Creates each component that is still null, in order, through the global COM factory.
    /// The occupant manager then has its city size set, with no null check. The lot manager is queried from the zone developer, also with no null check.
    /// Returns nothing. Init ignores the leftover return value from the last call.
    pub fn create_city_components(&self) {
        macro_rules! create {
            ($f:ident, $clsid:expr) => {
                if self.$f.borrow().is_none() {
                    #[allow(clippy::cast_sign_loss)]
                    gzcom_create($clsid as u32, &self.$f);
                }
            };
        }
        create!(simulator, 697352677);
        create!(terrain, -376466139i32);
        create!(surface_water, 193832923);
        create!(effects_manager, 1233268597);
        if self.occupant_manager.borrow().is_none() {
            gzcom_create(160405069, &self.occupant_manager);
            with_slot!(self, occupant_manager, |om| om.set_city_size(self.st.borrow().size_x, self.st.borrow().size_z));
        }
        create!(zone_developer, 1234148097);
        create!(lot_developer, -1450131488i32);
        create!(tract_developer, 697352514);
        create!(landfill_developer, -368454482i32);
        create!(airport_developer, -1440724575i32);
        create!(seaport_developer, -366802392i32);
        create!(park_manager, -1438652740i32);
        if self.lot_manager.borrow().is_none() {
            let zd = self.zone_developer.borrow().clone().expect("zone developer null (the original crashes)");
            let lm = zd.as_lot_manager();
            *self.lot_manager.borrow_mut() = lm;
        }
        create!(zone_manager, 697277229);
        create!(lot_configuration_manager, 697328320);
        create!(prop_developer, -1983606969i32);
        create!(network_lot_manager, -374944453i32);
        create!(city_detail_manager, -355157450i32);
        create!(clock24, -1477969623i32);
        create!(prop_manager, -1450132208i32);
        create!(network_manager, -913261242i32);
        create!(dispatch_manager, 1234222483);
        create!(aura_simulator, 160480728);
        create!(budget_simulator, -376390143i32);
        create!(building_development_simulator, -1987002758i32);
        create!(commercial_simulator, -1987002240i32);
        create!(crime_simulator, -1987002214i32);
        create!(demand_simulator, 697352178);
        create!(fire_protection_simulator, 697352282);
        create!(flammability_simulator, -376389563i32);
        create!(flora_simulator, -913260492i32);
        create!(industrial_simulator, -1450131422i32);
        create!(land_value_simulator, -376389234i32);
        create!(neighbors_simulator, -913260380i32);
        create!(ordinance_simulator, -1450131314i32);
        create!(plumbing_simulator, 160481397);
        create!(police_simulator, 1771094095);
        create!(pollution_simulator, -1987002267i32);
        create!(power_simulator, 160481285);
        create!(residential_simulator, 1234223123);
        create!(traffic_simulator, 1771094442);
        create!(weather_simulator, 697352636);
        create!(my_sim_agent_simulator, 702774764);
        create!(civic_building_simulator, 172045441);
        create!(disaster_layer, 1643555829);
        create!(demolition_utility, 160482186);
        create!(history_warehouse, -1980783306i32);
        create!(traffic_network, 1779401394);
        create!(vehicle_manager, -1450205893i32);
        create!(pedestrian_manager, -913335017i32);
        create!(aircraft_manager, -913334966i32);
        create!(watercraft_manager, -1450205912i32);
        create!(automata_script_system, 1243309646);
        create!(automata_controller_manager, -904607229i32);
        create!(city_situation_manager, 196166529);
        create!(advisor_system, 1242420758);
        create!(tutorial_system, -1439156485i32);
    }

    /// Runs only once, guarded by an init flag.
    /// Registers the shutdown notification for the 8 message types with the message server, using this city as the sink. Registers the init commands with the command server. Adds the CCM notification and the two cheats.
    /// Creates the components, calls the save layer's city-init hook, then calls each component's Init in order, with no null check.
    /// The birth date is the simulator's current day number, read right after the history warehouse's Init.
    /// If the cheat-history flag is clear and the CCM is present, clears the cheat code history.
    /// If the new city specification's flag is non-zero, the city is marked established.
    /// Sets the init flag to true and returns true.
    pub fn init_impl(&self) -> bool {
        if self.st.borrow().initialized != 0 {
            return true;
        }
        if let Some(ms2) = sl_ms2() {
            let t = self.as_target();
            for n in SHUTDOWN_NOTIFICATIONS {
                ms2.add_notification(&t, n);
            }
        }
        if let Some(cs) = ctx().try_command_server() {
            for (id, name) in INIT_COMMANDS {
                command_server_register(&*cs, id, name);
            }
        }
        if let Some(ccm) = ctx().try_ccm() {
            ccm_init(&*ccm, self);
        }
        self.create_city_components();
        ::av_lib::sl_accessor::on_city_init();
        with_slot!(self, simulator, |c| c.init());
        with_slot!(self, history_warehouse, |c| c.init());
        let date = with_slot!(self, simulator, |c| c.get_sim_date()).expect("GetSimDate null (the original crashes)");
        self.st.borrow_mut().birth_date = date.day_number();
        macro_rules! init {
            ($($f:ident),*) => {$( with_slot!(self, $f, |c| c.init()); )*};
        }
        init!(
            terrain,
            surface_water,
            effects_manager,
            automata_script_system,
            automata_controller_manager,
            occupant_manager,
            zone_manager,
            lot_configuration_manager,
            zone_developer,
            landfill_developer,
            airport_developer,
            seaport_developer,
            park_manager,
            lot_manager,
            clock24,
            prop_manager,
            network_manager,
            dispatch_manager,
            prop_developer,
            network_lot_manager,
            budget_simulator,
            ordinance_simulator,
            power_simulator,
            plumbing_simulator,
            neighbors_simulator,
            building_development_simulator,
            tract_developer,
            lot_developer,
            demand_simulator,
            aura_simulator,
            commercial_simulator,
            crime_simulator,
            fire_protection_simulator,
            flammability_simulator,
            flora_simulator,
            industrial_simulator,
            land_value_simulator,
            police_simulator,
            traffic_simulator,
            pollution_simulator,
            residential_simulator,
            weather_simulator,
            civic_building_simulator,
            disaster_layer,
            demolition_utility,
            traffic_network,
            vehicle_manager,
            pedestrian_manager,
            aircraft_manager,
            watercraft_manager,
            advisor_system,
            city_situation_manager,
            tutorial_system,
            my_sim_agent_simulator,
            city_detail_manager
        );
        if self.st.borrow().read_flag_4c == 0
            && let Some(ccm) = ctx().try_ccm()
        {
            ccm_clear_history(&*ccm);
        }
        let app = ctx().sc4();
        if new_city_spec_f208(&app.get_new_city_specification()) != 0 {
            self.st.borrow_mut().established = 1;
        }
        self.st.borrow_mut().initialized = 1;
        true
    }

    /// Always returns true. Message 650523459 writes the region view thumbnail, using void1 as the segment, void3 as the path, and treating data4 != 0 as the flag.
    /// Message 588130220 is a cheat, handled through the parsed command-line text. Cheat `0xea73fcd8` with at least two arguments sets the mayor name to argv[1]. Cheat `0xea73fcc2` sets the city name to argv[1].
    /// Command message types are dispatched to [`City::do_command`] with void1 and void2. Anything else does nothing.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match t {
            MSG_WRITE_REGION_VIEW_THUMBNAIL => {
                let (seg, path) = thumbnail_message_args(msg);
                let force = msg.get_data(4) != 0;
                self.write_region_view_thumbnail(&seg, &path, force);
            }
            MSG_CHEAT => {
                let text = cheat_text(msg);
                let args = script::lua::script_server::cmd_line(text.as_bytes());
                let id = msg.get_data(1);
                let arg1 = || EngineString::from_str(&String::from_utf8_lossy(&args[1]));
                if id == 0xea73fcd8 {
                    if args.len() >= 2 {
                        self.set_mayor_name(&arg1());
                    }
                } else if id == 0xea73fcc2 && args.len() >= 2 {
                    self.set_city_name(&arg1());
                }
            }
            0xabac4a22 | 0xcbac4b3f | 0xebac4b42 | 0x8bb5eae9 | 0xabb5eaeb | 0xebac4b41 | 1806453568 => {
                let (input, output) = command_param_sets(msg);
                self.do_command(t, input.as_ref(), output.as_ref());
            }
            _ => {}
        }
        true
    }

    /// Command cases handled by `do_command`, using the message's input and output parameter sets. Neither is null-checked, so both are expected to be non-null.
    /// `GetCitySize` (`0xabac4a22`): output parameter 0 gets the cell count in x, and parameter 1 gets the cell count in z.
    /// `GetCityName` (`0xcbac4b3f`) and `GetMayorName` (`0xebac4b41`): output parameter 0 gets the city or mayor name.
    /// `SetCityName` (1806453568) and `SetMayorName` (`0xebac4b42`): input parameter 0 is read as a string. If it is non-empty, it sets the city or mayor name.
    /// `GetCityEstablished` (`0x8bb5eae9`): output parameter 0 gets whether the city is established.
    /// `SetCityEstablished` (`0xabb5eaeb`): if input parameter 0 is present and its bool value is false, output status parameter 2 is set. Otherwise the city is set to established.
    pub fn do_command(
        &self,
        t: u32,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
    ) {
        let out = || output.expect("command output null (the original crashes)");
        let inp = || input.expect("command input null (the original crashes)");
        match t {
            0xabac4a22 => {
                out().set_parameter(0, &*variant_i32(self.st.borrow().cell_count_x));
                out().set_parameter(1, &*variant_i32(self.st.borrow().cell_count_z));
            }
            0xcbac4b3f => {
                let v = variant_string(&self.st.borrow().city_name);
                out().set_parameter(0, &*v);
            }
            0xebac4b41 => {
                let v = variant_string(&self.st.borrow().mayor_name);
                out().set_parameter(0, &*v);
            }
            0xebac4b42 | 1806453568 => {
                let mut s = EngineString::new();
                inp().index(0).expect("operator[](0) null (the original crashes)").get_val_string(&mut s);
                if !s.as_str().is_empty() {
                    if t == 1806453568 {
                        self.set_city_name(&s);
                    } else {
                        self.set_mayor_name(&s);
                    }
                }
            }
            0x8bb5eae9 => {
                out().set_parameter(0, &*variant_bool(self.get_established()));
            }
            0xabb5eaeb => {
                if let Some(p) = inp().get_parameter(0)
                    && !p.get_val_bool_2()
                {
                    out().set_status_parameter_value(2);
                    return;
                }
                self.set_established(true);
            }
            _ => {}
        }
    }

    /// Writes the city to the stream. Returns false straight away if the stream already has an error.
    /// Writes version 12, the property holder, the scalar fields and the six names in order. Then it writes each component's serialized form, followed by the field at offset 0x3b0.
    /// Clears the CCM cheat history, then writes the cheat record (type `0x89d8b5ee`, instance `0x69d9a2f1`, group 0, version 1).
    /// Finally writes the retained records into the stream's segment. Returns true only if no error is set.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        if s.get_error() {
            return false;
        }
        s.set_uint16(CITY_STREAM_VERSION);
        self.property_holder.write(s);
        self.st.borrow().write_header(s);
        let su = s;
        macro_rules! wr {
            ($($f:ident),*) => {$({
                let c = self.$f.borrow().clone();
                ::av_lib::load_save::write_serializable_rc(su, c.as_ref());
            })*};
        }
        wr!(
            history_warehouse,
            demolition_utility,
            dispatch_manager,
            occupant_manager,
            prop_manager,
            zone_manager,
            zone_developer,
            lot_manager,
            lot_configuration_manager,
            prop_developer,
            network_lot_manager,
            landfill_developer,
            airport_developer,
            seaport_developer,
            park_manager,
            lot_developer,
            tract_developer,
            simulator,
            aura_simulator,
            budget_simulator,
            building_development_simulator,
            commercial_simulator,
            crime_simulator,
            demand_simulator,
            fire_protection_simulator,
            flammability_simulator,
            flora_simulator,
            industrial_simulator,
            land_value_simulator,
            neighbors_simulator,
            ordinance_simulator,
            plumbing_simulator,
            police_simulator,
            pollution_simulator,
            power_simulator,
            residential_simulator,
            traffic_simulator,
            weather_simulator,
            civic_building_simulator,
            automata_script_system,
            automata_controller_manager,
            traffic_network,
            vehicle_manager,
            pedestrian_manager,
            aircraft_manager,
            watercraft_manager,
            advisor_system,
            tutorial_system,
            terrain,
            clock24,
            city_detail_manager,
            city_situation_manager,
            network_manager
        );
        s.set_uint8(self.st.borrow().write_region_thumbnail);
        let ccm = ctx().try_ccm();
        if let Some(ccm) = &ccm {
            ccm_clear_history(&**ccm);
        }
        {
            let rec = auto_save_record(s, CHEAT_RECORD_TYPE, CHEAT_RECORD_GROUP, 0, 1);
            if let (Some(ccm), Some(r)) = (&ccm, &rec.serial_record) {
                ccm_write_save_data(&**ccm, &**r);
            }
        }
        let seg =
            su.as_db_segment_o_stream().and_then(|os| os.get_segment().and_then(|d| d.as_igz_persist_db_segment()));
        match seg {
            Some(seg) => {
                self.write_retained_records(&*seg);
            }
            None => assert!(
                self.st.borrow().retained_records.is_empty(),
                "WriteRetainedRecords on a null segment (the original crashes)"
            ),
        }
        !s.get_error()
    }

    /// Reads the city from the stream and sets the read flag first.
    /// Returns false if the stream has an error or the version is outside 8..=12.
    /// Reads the fields in the same order that Write puts them. Versions below 10 have no difficulty byte, so it is derived from the established state: 2 if established, otherwise 0.
    /// If the city is not established, the city name is loaded from the string table (group `0x6a2369aa`, instance `0xaa73bc4e`).
    /// Components are read by deserialization. Each member is cleared first. The city detail manager is read from version 9, the situation manager from 11, and the network manager from 12.
    /// Then reads the field at offset 0x3b0. If the CCM is present, the cheat record (version 1) is passed to set the cheat save data.
    /// The localized city and mayor names are read from string records in the stream's segment, using the current language, and applied through the set-name methods. Then the retained records are read, and the function returns true.
    /// The version starts at 0, so a failed read leaves it as an unknown version.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.st.borrow_mut().read_flag_4c = 1;
        if s.get_error() {
            return false;
        }
        let mut ver: u16 = 0;
        s.get_uint16(&mut ver);
        if ver.wrapping_sub(8) > 4 {
            return false;
        }
        self.property_holder.read(s);
        if self.st.borrow_mut().read_header_checked(s, ver).is_err() {
            return false;
        }
        if self.st.borrow().established == 0 {
            let mut name = EngineString::new();
            ::av_lib::sl_string::load_string(&mut name, DEFAULT_CITY_NAME_STRING.0, DEFAULT_CITY_NAME_STRING.1, None);
            self.st.borrow_mut().city_name = name;
        }
        let su = s;
        macro_rules! rd {
            ($($f:ident, $iid:expr;)*) => {$({
                let out = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
                *self.$f.borrow_mut() = out;
            })*};
        }
        rd! {
            history_warehouse, 1777641475; demolition_utility, 652075754; dispatch_manager, 1765812460;
            occupant_manager, -960789708i32; prop_manager, 674393918; zone_manager, 1734681651;
            zone_developer, -401019605i32; lot_manager, 1746470333; lot_configuration_manager, -923943232i32;
            prop_developer, -375262026i32; network_lot_manager, -1985627585i32;
            landfill_developer, -1979067134i32; airport_developer, -366979955i32;
            seaport_developer, -903676354i32; park_manager, -1438652740i32; lot_developer, 1209591250;
            tract_developer, -1474761445i32; simulator, -2037029298i32; aura_simulator, -948705152i32;
            budget_simulator, 1735572771; building_development_simulator, 125910702;
            commercial_simulator, 125484722; crime_simulator, 1734710613; demand_simulator, 1201045014;
            fire_protection_simulator, -1997190021i32; flammability_simulator, 1223955991;
            flora_simulator, 113664375; industrial_simulator, 1199218301; land_value_simulator, -411558516i32;
            neighbors_simulator, 125042416; ordinance_simulator, 1092172858; plumbing_simulator, 1199058124;
            police_simulator, 1734711445; pollution_simulator, -2022604308i32; power_simulator, -370688011i32;
            residential_simulator, 125485550; traffic_simulator, 1744994103; weather_simulator, -960077243i32;
            civic_building_simulator, -1975438801i32; automata_script_system, -1977915833i32;
            automata_controller_manager, -904607236i32; traffic_network, -904953415i32;
            vehicle_manager, 160406516; pedestrian_manager, 160406516; aircraft_manager, 160406516;
            watercraft_manager, 160406516; advisor_system, 1242420759; tutorial_system, -1439156490i32;
            terrain, -955526274i32; clock24, 1746654522;
        }
        if ver >= 9 {
            rd! { city_detail_manager, 1792326129; }
            if ver >= 11 {
                rd! { city_situation_manager, 1806779258; }
                if ver >= 12 {
                    rd! { network_manager, -1451864948i32; }
                }
            }
        }
        let mut b = self.st.borrow().write_region_thumbnail;
        s.get_uint8(&mut b);
        self.st.borrow_mut().write_region_thumbnail = b;
        {
            let rec = auto_load_record(s, CHEAT_RECORD_TYPE, CHEAT_RECORD_GROUP, 0);
            if let Some(r) = &rec.serial_record
                && rec.version == 1
                && let Some(ccm) = ctx().try_ccm()
            {
                ccm_read_save_data(&*ccm, &**r);
            }
        }
        let lang = lm_language();
        let seg =
            su.as_db_segment_i_stream().and_then(|is| is.get_segment().and_then(|d| d.as_igz_persist_db_segment()));
        let seg = seg.expect(
            "Read without a DB segment: SC4ReadStringRecord/ReadRetainedRecords on null (the original crashes)",
        );
        let mut name = EngineString::new();
        if ::av_lib::load_save_help_extra::load_string_record(&*seg, CITY_NAME_STRING_RECORD, lang, &mut name) {
            self.set_city_name(&name);
        }
        if ::av_lib::load_save_help_extra::load_string_record(&*seg, MAYOR_NAME_STRING_RECORD, lang, &mut name) {
            self.set_mayor_name(&name);
        }
        self.read_retained_records(&seg);
        true
    }
}

impl Serializable for City {
    /// Writes the city by delegating to [`City::write_impl`].
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }

    /// Reads the city by delegating to [`City::read_impl`].
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }

    /// Returns the class ID of the city.
    fn get_gzclsid(&self) -> u32 {
        City::get_gzclsid(self)
    }
}

#[cfg(test)]
mod tests_size_type;

#[cfg(test)]
mod tests_drop;

#[cfg(test)]
mod tests_plain_state;
