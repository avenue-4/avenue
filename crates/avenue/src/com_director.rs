//! Director ID of the root COM director, and the class registry of the whole game.
//! It adds 14 child directors to the root and registers 190 class entries (179 class/factory pairs and the 11 `SimGrid` factories), in the order the constructor registers them.
//! A class with a Rust port registers its constructor in a `crate::com::ComRc` (`crate::com::classes::factory`). Every other entry registers `not_ported_factory!`, so `GetClassObject` fails for it just as it does for an unregistered CLSID, and the caller takes the fallback (see `not_ported`). `ClassEntry::ported()` reports which.

use av_base::Framework;
use av_iface::prelude::ctx;
use framework::class_registry::COMDllDirector;

use crate::com_director2;

/// Director ID of the COM director: 1674316536 (0x63cc0af8).
pub const DIRECTOR_ID: u32 = 0x63cc0af8;

/// One `AddCls` of the ctor, in order.
pub struct ClassEntry {
    pub clsid: u32,
    pub class_name: &'static str,
    /// Label of the module that owns the class in the original's class table.
    pub owner: &'static str,
}

impl ClassEntry {
    /// Whether the factory creates a ported Rust class.
    pub fn ported(&self) -> bool {
        crate::com::classes::factory(self.clsid).is_some()
    }
}

/// Class entries in registration order. Each CLSID is the value that class's CLSID accessor returns (for example, the city class uses -1987001486 = 0x8990c372). The owning module is the directory of the class's source.
/// The 11 `SimGrid` entries use literal CLSIDs 1236919809..1236919819 (0x49b9e601..0x49b9e60b) and are created by the `create_sc4_sim_grid_*` functions.
macro_rules! class_list {
    ($($clsid:literal, $name:literal, $owner:literal;)*) => {
        static TABLE: [ClassEntry; 190] = [
            $(ClassEntry { clsid: $clsid, class_name: $name, owner: $owner }),*
        ];

        /// The 190 `AddCls` calls of the ctor, in its order.
        fn add_classes(d: &mut COMDllDirector) {
            $(d.add_class(
                $clsid,
                $crate::com::classes::factory($clsid).unwrap_or($crate::not_ported_factory!($name, $owner)),
            );)*
        }
    };
}

class_list! {
    0x252294e9, "cGZMessageServer2", "GZFrame/Rizzo";
    0x452294df, "cGZMessageQueueManager2", "GZFrame/Rizzo";
    0x46df45e7, "cRZMessage2Standard", "GZFrame/Rizzo";
    0xcbd101a9, "cGZLuaScriptServer", "GZFrame/Tools";
    0xeba2be1a, "cGZWinLuaScriptConsole", "GZFrame/Tools";
    0x6ba6cd0c, "cGZWinLuaScriptView", "GZFrame/Tools";
    0xabd63ed3, "cGZWinLuaScriptViewCallStack", "GZFrame/Tools";
    0x6bd941eb, "cGZWinLuaScriptViewVariables", "GZFrame/Tools";
    0xebd9423c, "cGZWinLuaScriptViewBreakpoints", "GZFrame/Tools";
    0xe9c622d8, "cSC43DRender", "SC4000App";
    0xe9c6262a, "cS3DCamera", "S3DLib";
    0xc9c628ec, "cSC4CameraControl", "SC4000App";
    0xa9c73857, "cSC4AnimationTickManager", "SC4000App";
    0xa9c741b3, "cSC4ModelMaker", "SC4000App";
    0x3ab50e2a, "cS3DFSHTextureFactory", "S3DLib";
    0xfad0f0b6, "cS3DResModelFactory", "S3DLib";
    0x8990c12d, "cSC4Demand", "SC4Lib";
    0xa83479ea, "cSC4PropPlacementPropertiesFactory", "SC4Lib";
    0x496678fe, "cSC4PathInfoFactory", "SC4Automata";
    0x0b8da7db, "cSTESurfaceWater", "SC4000App";
    0xe98f9525, "cSTETerrain", "SC4000App";
    0xc9b84e10, "cSTETerrainView3D", "SC4000App";
    0xa7e7f929, "cSC424HourClock", "SC4000App";
    0x8990c372, "cSC4City", "SC4000App";
    0x6a037c24, "cSC4RegionalCity", "SC4000App";
    0x0990c38a, "cSC4Demolition", "SC4000App";
    0xc990bd46, "cSC4NetworkManager", "SC4Networks";
    0x4990bd93, "cSC4DispatchManager", "SC4000App";
    0xa990bd10, "cSC4PropManager", "SC4000App";
    0x298f9b2d, "cSC4ZoneManager", "SC4000App";
    0x299062c0, "cSC4LotConfigurationManager", "SC4000App";
    0x89c48f47, "cSC4PropDeveloper", "SC4Sim";
    0x89c49986, "cSC4WealthRequester", "SC4Sim";
    0xe9a6cd3b, "cSC4NetworkLotManager", "SC4Networks";
    0x0990c138, "cSC4GrowthDeveloper", "SC4Sim";
    0xc9bd5d4a, "cSC4Lot", "SC4Sim";
    0x4a232da8, "cSC4BusinessUnit", "SC4Sim";
    0x498f9b01, "cSC4ZoneDeveloper", "SC4Sim";
    0xa990bfe0, "cSC4LotDeveloper", "SC4Sim";
    0x2990c142, "cSC4TractDeveloper", "SC4Sim";
    0x89efa536, "cSC4HistoryWarehouse", "SC4000App";
    0x6a0f82b2, "cSC4TrafficNetworkMap", "SC4000App";
    0xea09d4ae, "cSC4LandfillDeveloper", "SC4Sim";
    0xaa2049a1, "cSC4AirportDeveloper", "SC4Sim";
    0xea230a28, "cSC4SeaportDeveloper", "SC4Sim";
    0xaa3fe6bc, "cSC4ParkManager", "SC4Sim";
    0xead4ba36, "cSC4CityDetailManager", "SC4000App";
    0xa956ad14, "cSC4EffectsParser", "SC4Effects";
    0x49822f75, "cSC4EffectsManager", "SC4Effects";
    0x2a5118ad, "cSC4EffectsResource", "SC4Effects";
    0xea5118b5, "cSC4EffectsResourceFactory", "SC4Effects";
    0x0a1d8285, "cSC4ConfigRuleManager", "SC4000App";
    0x9ac0e23c, "cS3DTextureBindingFactory", "S3DLib";
    0x9ac0e23d, "cS3DMaterialManager", "S3DLib";
    0x49b9e601, "SC4SimGridBool8", "SC4000App";
    0x49b9e602, "SC4SimGridUint8", "SC4000App";
    0x49b9e603, "SC4SimGridSint8", "SC4000App";
    0x49b9e604, "SC4SimGridUint16", "SC4000App";
    0x49b9e605, "SC4SimGridSint16", "SC4000App";
    0x49b9e606, "SC4SimGridUint32", "SC4000App";
    0x49b9e607, "SC4SimGridSint32", "SC4000App";
    0x49b9e608, "SC4SimGridUint64", "SC4000App";
    0x49b9e609, "SC4SimGridSint64", "SC4000App";
    0x49b9e60a, "SC4SimGridFloat32", "SC4000App";
    0x49b9e60b, "SC4SimGridFloat64", "SC4000App";
    0x098f964d, "cSC4OccupantManager", "SC4000App";
    0xa9bc9ab6, "cSC4Occupant", "SC4Lib";
    0xa9bd882d, "cSC4BuildingOccupant", "SC4000App";
    0x49c05b9f, "cSC4PipeOccupant", "SC4Networks";
    0xca16374f, "cSC4SubwayOccupant", "SC4Networks";
    0xea0a5acf, "cSC4PipeConnectionOccupant", "SC4Networks";
    0xca15ed6b, "cSC4SubwayConnectionOccupant", "SC4Networks";
    0x29d25f1d, "cSC4FireOccupant", "SC4000App";
    0xc9c05c5d, "cSC4PowerLineOccupant", "SC4Networks";
    0x09c05c6a, "cSC4PowerPoleOccupant", "SC4Networks";
    0xc9c05c6e, "cSC4NetworkOccupant", "SC4Networks";
    0x49c1a034, "cSC4NetworkOccupantWithPreBuiltModel", "SC4Networks";
    0x49cc1bcd, "cSC4NetworkBridgeOccupant", "SC4Networks";
    0x8a4bd52b, "cSC4NetworkTunnelOccupant", "SC4Networks";
    0x49b6d69b, "cSC4PylonOccupant", "SC4Lib";
    0x2977aa47, "cSC4PropOccupant", "SC4Lib";
    0x2977aa48, "cSC4PropOccupantTerrainDecal", "SC4Lib";
    0x2977aa49, "cSC4PropOccupantVisualEffect", "SC4Lib";
    0x2a4017a0, "cSC4PropOccupantAutomataController", "SC4Lib";
    0xc9efb016, "cSC4PropOccupantBurntBuilding", "SC4Lib";
    0xa9c05c85, "cSC4FloraOccupant", "SC4000App";
    0xa97f909e, "cSC4ConstructionOccupant", "SC4Lib";
    0x49c05c8f, "cSC4FoundationOccupant", "SC4Lib";
    0xc97f987c, "cSC4LotBaseTextureOccupant", "SC4Lib";
    0x49c05c9f, "cSC4LotRetainingWallOccupant", "SC4Lib";
    0x8a22bebe, "cSC4LandfillOccupant", "SC4000App";
    0xab72fbb3, "cSC4SignpostOccupant", "SC4Lib";
    0x8b79c707, "cSC4TextDecalOccupant", "SC4Lib";
    0xa9c74dc9, "cSC4OccupantFilter", "SC4Lib";
    0xc9c75eae, "cSC4DefaultOccupantFilter", "SC4Lib";
    0xe9c75ed1, "cSC4OccupantTypeFilter", "SC4Lib";
    0xe9c75ee8, "cSC4OccupantTypesFilter", "SC4Lib";
    0xca0e3852, "cSC4ComplexViewOccupantFilter", "SC4UI";
    0xaa25cb90, "cSC4OccupantTypesFilterHashed", "SC4Lib";
    0x8a7a1c2c, "cSC4RealisticOccupantFilter", "SC4Lib";
    0xeac3a3d2, "cSC4NetworkOccupantFilter", "SC4Lib";
    0xaac3c01d, "cSC4ViewLevelOccupantFilter", "SC4Lib";
    0x0bceb6c2, "cSC4StringSpecificationOccupantFilter", "SC4Lib";
    0x6a19bdd8, "cSC4PipeCustomView", "SC4Networks";
    0x4a19bde3, "cSC4SubwayCustomView", "SC4Networks";
    0x4b8ea424, "cSC4NetworkLayoutCustomView", "SC4Networks";
    0x2990c1e5, "cSC4Simulator", "SC4Sim";
    0x2990c1bc, "cSC4WeatherSimulator", "SC4Sim";
    0xc990c034, "cSC4FloraSimulator", "SC4Sim";
    0x0990bdd8, "cSC4AuraSimulator", "SC4Sim";
    0xe990be01, "cSC4BudgetSimulator", "SC4Sim";
    0x8990be7a, "cSC4BuildingDevelopmentSimulator", "SC4Sim";
    0x8990c080, "cSC4CommercialSimulator", "SC4Sim";
    0x8990c09a, "cSC4CrimeSimulator", "SC4Sim";
    0x2990bff2, "cSC4DemandSimulator", "SC4Sim";
    0xe990bffc, "cSC4DepartmentBudget", "SC4Sim";
    0xaa313c9f, "cSC4LineItem", "SC4Sim";
    0x2990c05a, "cSC4FireProtectionSimulator", "SC4Sim";
    0xe990c045, "cSC4FlammabilitySimulator", "SC4Sim";
    0xa990c022, "cSC4IndustrialSimulator", "SC4Sim";
    0xe990c18e, "cSC4LandValueSimulator", "SC4Sim";
    0xc990c0a4, "cSC4NeighborsSimulator", "SC4Sim";
    0x0a134f24, "cSC4NeighborConnection", "SC4Sim";
    0x2a134f42, "cSC4NeighborDeal", "SC4Sim";
    0xa990c08e, "cSC4OrdinanceSimulator", "SC4Sim";
    0x0990c075, "cSC4PlumbingSimulator", "SC4Sim";
    0x6990c04f, "cSC4PoliceSimulator", "SC4Sim";
    0x8990c065, "cSC4PollutionSimulator", "SC4Sim";
    0x0990c005, "cSC4PowerSimulator", "SC4Sim";
    0x4990c013, "cSC4ResidentialSimulator", "SC4Sim";
    0x6990c1aa, "cSC4TrafficSimulator", "SC4Sim";
    0x0a413481, "cSC4CivicBuildingSimulator", "SC4Sim";
    0x29e37dec, "cSC4MySimAgentSimulator", "SC4Advisors";
    0x0c0b06e8, "cSC4PoliceHelicopterDispatchSource", "SC4Sim";
    0x4c0ae114, "cSC4FirePlaneDispatchSource", "SC4Sim";
    0x61f6abf5, "cSC4DisasterLayer", "SC4Disasters";
    0x69c1718e, "cSC4DisasterManagerFire", "SC4Disasters";
    0x69c1718f, "cSC4DisasterInstanceFire", "SC4Disasters";
    0x0a086bd3, "cSC4DisasterManagerEarthquake", "SC4Disasters";
    0xaa086d86, "cSC4DisasterInstanceEarthquake", "SC4Disasters";
    0x4a132fdf, "cSC4DisasterManagerPipeBurst", "SC4Disasters";
    0x0a133012, "cSC4DisasterInstancePipeBurst", "SC4Disasters";
    0xa9b5ab9f, "cSC4DisasterManagerVolcano", "SC4Disasters";
    0x29b5ab89, "cSC4DisasterInstanceVolcano", "SC4Disasters";
    0x4a38206c, "cSC4DisasterManagerRiot", "SC4Disasters";
    0x4a38206d, "cSC4DisasterInstanceRiot", "SC4Disasters";
    0x6a7b3e9b, "cSC4DisasterManagerEffect", "SC4Disasters";
    0xebfb0402, "cSC4DisasterManagerToxic", "SC4Disasters";
    0x8a09f5f4, "cSC4Advice", "SC4Advisors";
    0xeac937b4, "cSC4Advisor", "SC4Advisors";
    0x4a0dd616, "cSC4AdvisorSystem", "SC4Advisors";
    0x6a26d049, "cSC4AdviceSubject", "SC4Advisors";
    0xaa371c32, "cSC4RewardAdvice", "SC4Advisors";
    0x6a9335de, "cSC4MySimAdvice", "SC4Advisors";
    0x6a3848db, "cSC4AdviceNeghborDeal", "SC4Advisors";
    0x6b70efad, "cSC4MySimBalloonAdvice", "SC4Advisors";
    0xea19e825, "cSC4AdvisorSafety", "SC4Advisors";
    0xca2c2a2f, "cSC4AdvisorUtility", "SC4Advisors";
    0x4a3ad3e1, "cSC4AdvisorTraffic", "SC4Advisors";
    0xaa5292d7, "cSC4AdvisorFinance", "SC4Advisors";
    0x2a5f877d, "cSC4AdvisorCityPlanning", "SC4Advisors";
    0x6a5f8755, "cSC4AdvisorHQ", "SC4Advisors";
    0xca09f543, "cSC4AdvisorBase", "SC4Advisors";
    0x4be372cd, "cSC4AdvisorCitySituations", "SC4Advisors";
    0x8be3753b, "cSC4CitySituationAdvice", "SC4Advisors";
    0xaa3836fb, "cSC4TutorialSystem", "SC4Advisors";
    0x4a1dbbbf, "cSC4MySim", "SC4Advisors";
    0xcbc14674, "cSC4MySimDispatch", "SC4Advisors";
    0x0bf606a5, "cSC4MyStreetSim", "SC4Advisors";
    0x8bd4fc74, "cSC4OrdinanceSimple", "SC4Sim";
    0xa2bf1ddc, "cSC4OrdinanceCarpoolIncentive", "SC4Sim";
    0xa2bf1e43, "cSC4OrdinanceCleanAir", "SC4Sim";
    0x00d0723d, "cSC4OrdinanceCommunityCPRTraining", "SC4Sim";
    0x40d07236, "cSC4OrdinanceFreeClinics", "SC4Sim";
    0x815b4cef, "cSC4OrdinanceJuniorSportsLeague", "SC4Sim";
    0x22f6e80c, "cSC4OrdinanceLandfillGasRecovery", "SC4Sim";
    0xa0d07129, "cSC4OrdinanceLegalizeGambling", "SC4Sim";
    0x62bf1daa, "cSC4OrdinanceMandatorySmokeDetectors", "SC4Sim";
    0x62bf1db9, "cSC4OrdinanceNeighborhoodWatch", "SC4Sim";
    0xe0d0722e, "cSC4OrdinanceNuclearFreeZone", "SC4Sim";
    0x22f6e81b, "cSC4OrdinancePaperReductionAct", "SC4Sim";
    0x82b9999b, "cSC4OrdinancePowerConservation", "SC4Sim";
    0xe0d07233, "cSC4OrdinanceProReadingCampaign", "SC4Sim";
    0xa2bf1de5, "cSC4OrdinanceShuttleService", "SC4Sim";
    0xc2f6e81f, "cSC4OrdinanceTireRecycling", "SC4Sim";
    0x62f6e7cf, "cSC4OrdinanceTouristPromotion", "SC4Sim";
    0x42bf1e18, "cSC4OrdinanceTrashPresort", "SC4Sim";
    0xc2bf1e04, "cSC4OrdinanceVehicleEmissionStandard", "SC4Sim";
    0x02bf1dfa, "cSC4OrdinanceWaterConservation", "SC4Sim";
    0xc2bf1dc5, "cSC4OrdinanceYouthCurfew", "SC4Sim";
}

/// Class table registered by the director constructor, in registration order.
pub fn class_table() -> &'static [ClassEntry] {
    &TABLE
}

/// A `graphic::director::COMDirector` as the `COMDllDirector` the
/// original has in its place: the children first (as the ctors do with
/// `AddDirector`), then one `AddCls` per class, in order.
fn from_graphic(d: &graphic::director::COMDirector) -> COMDllDirector {
    let mut r = COMDllDirector::new();
    for child in &d.children {
        r.add_director(from_graphic(child));
    }
    for c in &d.classes {
        r.add_class_rc(c.clsid, c.create);
    }
    r
}

/// `GetCOMDllDirector()->AddDirector(child)`: the root director of the
/// framework of this thread. The `RefMut` of `fw.com()` lives only for this
/// statement, so no code of another crate runs while it is held.
fn add_to_root(fw: &Framework, child: COMDllDirector) {
    fw.com().root_director_mut().add_director(child);
}

/// The 14 child directors added by the constructor, in order.
/// `(S)` marks a director that is also started right after being added. The other four (Font, `Graphic`, `ResMan`, `Window`) are not started here.
fn add_child_directors(fw: &Framework) {
    // GetScriptedWindowCOMDirector (S)
    add_to_root(fw, com_director2::scripted_window_com_director());
    let _ = on_start();
    // GetGDriversCOMDirector (S)
    add_to_root(fw, com_director2::gdrivers_com_director());
    let _ = on_start();
    // GetFontComDirector
    add_to_root(fw, from_graphic(&graphic::director::font_director()));
    // GetDrawCOMDllDirector (S). Its OnStart makes the draw system and
    // AddSystemService's it; when the front end already put one up
    // (av_win::graphic_bind, the draw system Window draws with), the framework
    // would refuse a second service with the same ID and the director's
    // object would go: the port skips the call then, so framework's draw system
    // stays the one the screen is drawn with.
    let draw = graphic::director::gzdraw_director();
    add_to_root(fw, from_graphic(&draw));
    if graphic::draw::draw_system().is_none() {
        let _ = graphic::director::gzdraw_director_on_start(&draw);
    }
    // GetGraphicCOMDllDirector
    add_to_root(fw, from_graphic(&graphic::director::gzgraphic_director()));
    // GetResManCOMDirector
    // the child director is built in crate::com::directors (J1)
    let _ = crate::com::directors::gzresman(fw, add_to_root);
    // GetResourceCOMDirectorW32 (S)
    // the child director is built in crate::com::directors (J1)
    let _ = crate::com::directors::gzresource_w32(fw, add_to_root);
    // GetWinCOMDllDirector: Window keeps its own class registry
    // (`av_win::com::add_cls`); the root gets the director whose entries forward to it.
    av_win::com::register_director();
    add_to_root(fw, av_win::com::com_director());
    // GetImageCOMDllDirector (S)
    // the child director is built in crate::com::directors (J1)
    let _ = crate::com::directors::gimex(fw, add_to_root);
    // GetResourceLibCOMDirector (S)
    // the child director is built in crate::com::directors (J1)
    let _ = crate::com::directors::register_resource_lib(fw, add_to_root);
    // GetScriptCOMDirector (S)
    // the child director is built in crate::com::directors (J1)
    let _ = crate::com::directors::gzscript(fw, add_to_root);
    // GetUIScriptCOMDirector (S)
    // the child director is built in crate::com::directors (J1)
    let _ = crate::com::directors::gzuiscript(fw, add_to_root);
    // AutomataGetCOMDirector (S)
    // the child director is built in crate::com::directors_automata (J1)
    let _ = crate::com::directors_automata::automata(fw, add_to_root);
    // The Lua COM director (started, marked `(S)` above): its four class entries report 'not creatable' (`av_lua::lua_com_director`), and its start hook only returns 1.
    // The root holds directors as owned values rather than pointers.
    let mut sclua = ::av_lua::lua_com_director::LuaCOMDirector::new();
    add_to_root(fw, std::mem::take(&mut sclua.base));
    let _ = sclua.on_start();
}

/// Builds the director. If a framework root exists for this thread, the child directors are added to it first, as the constructor does.
/// Returns the director so the app's COM-director setup can add it to the root with `AddDirector`.
pub fn get_com_director() -> COMDllDirector {
    if let Some(fw) = ctx().try_fw() {
        add_child_directors(&fw);
    }
    let mut d = COMDllDirector::new();
    add_classes(&mut d);
    d
}

/// Start hook: the class does not override the default, which only returns true.
pub fn on_start() -> bool {
    true
}

// ---------------------------------------------------------------------------------------------
// The SimGrid factories and the function-local static directors (sheet R-O0-04)
// ---------------------------------------------------------------------------------------------

use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::sim_grid::SimGrid;

/// Creates the 'Bool8' `SimGrid` (CLSID 0x49b9e602), allocated at 0x58 bytes.
/// It is backed by a `u8` grid, not a bool grid. This mismatch is kept on purpose.
pub fn create_sim_grid_bool8() -> Rc<SimGrid<u8>> {
    SimGrid::<u8>::new()
}
/// Creates a `SimGrid` of `u8` cells.
pub fn create_sim_grid_uint8() -> Rc<SimGrid<u8>> {
    SimGrid::<u8>::new()
}
/// Creates a `SimGrid` of `i8` cells.
pub fn create_sim_grid_sint8() -> Rc<SimGrid<i8>> {
    SimGrid::<i8>::new()
}
/// Creates a `SimGrid` of `u16` cells.
pub fn create_sim_grid_uint16() -> Rc<SimGrid<u16>> {
    SimGrid::<u16>::new()
}
/// Creates a `SimGrid` of `i16` cells.
pub fn create_sim_grid_sint16() -> Rc<SimGrid<i16>> {
    SimGrid::<i16>::new()
}
/// Creates a `SimGrid` of `u32` cells.
pub fn create_sim_grid_uint32() -> Rc<SimGrid<u32>> {
    SimGrid::<u32>::new()
}
/// Creates a `SimGrid` of `i32` cells.
pub fn create_sim_grid_sint32() -> Rc<SimGrid<i32>> {
    SimGrid::<i32>::new()
}
/// Creates a `SimGrid` of `u64` cells.
pub fn create_sim_grid_uint64() -> Rc<SimGrid<u64>> {
    SimGrid::<u64>::new()
}
/// Creates a `SimGrid` of `i64` cells.
pub fn create_sim_grid_sint64() -> Rc<SimGrid<i64>> {
    SimGrid::<i64>::new()
}
/// Creates a `SimGrid` of `f32` cells.
pub fn create_sim_grid_float32() -> Rc<SimGrid<f32>> {
    SimGrid::<f32>::new()
}
/// Creates a `SimGrid` of `f64` cells.
pub fn create_sim_grid_float64() -> Rc<SimGrid<f64>> {
    SimGrid::<f64>::new()
}

// Nothing to tear down: the base director is dropped along with its owner.

thread_local! {
    static SCLUA_DIRECTOR: RefCell<Option<Rc<RefCell<::av_lua::lua_com_director::LuaCOMDirector>>>> = const { RefCell::new(None) };
    static AUTOMATA_DIRECTOR: RefCell<Option<Rc<RefCell<::av_automata::automata_com_director::AutomataCOMDirector>>>> = const { RefCell::new(None) };
    static RESLIB_DIRECTOR: RefCell<Option<Rc<::av_res::res_lib_com_director::ResourceLibCOMDirector>>> = const { RefCell::new(None) };
}

/// Returns this thread's automata director, created on first call.
/// It is shared as an `Rc`, wrapped in `RefCell` because the director's slots take `&mut`.
pub fn automata_get_com_director() -> Rc<RefCell<::av_automata::automata_com_director::AutomataCOMDirector>> {
    AUTOMATA_DIRECTOR.with(|d| {
        d.borrow_mut()
            .get_or_insert_with(|| {
                Rc::new(RefCell::new(::av_automata::automata_com_director::AutomataCOMDirector::new()))
            })
            .clone()
    })
}

/// Returns this thread's resource-library director, created once per thread, since the director is an `Rc`.
pub fn get_resource_lib_com_director() -> Rc<::av_res::res_lib_com_director::ResourceLibCOMDirector> {
    RESLIB_DIRECTOR.with(|d| {
        d.borrow_mut().get_or_insert_with(::av_res::res_lib_com_director::ResourceLibCOMDirector::new).clone()
    })
}

/// Returns this thread's Lua director, created once per thread.
pub fn get_sclua_com_director() -> Rc<RefCell<::av_lua::lua_com_director::LuaCOMDirector>> {
    SCLUA_DIRECTOR.with(|d| {
        d.borrow_mut()
            .get_or_insert_with(|| Rc::new(RefCell::new(::av_lua::lua_com_director::LuaCOMDirector::new())))
            .clone()
    })
}

/// Builds the scripted-window director on each call. The constructor adds it to the root director once.
pub fn get_scripted_window_com_director() -> COMDllDirector {
    com_director2::scripted_window_com_director()
}

/// Builds the `GDrivers` director on each call. The caller adds it to the root director.
pub fn get_gdrivers_com_director() -> COMDllDirector {
    com_director2::gdrivers_com_director()
}
