//! Byte-identical saves against a file the retail game wrote.
//!
//! The records are cut out of `scenarios/fixtures/E2E-Big-City-10y.sc4` (written by the original game), read with the
//! port's simulator, written back, and the bytes must equal the original's. Every record in that file starts with a
//! 16-byte object header (total length, then three words the serializer writes around the class's own bytes); the
//! class's own `Write` output is what follows.
//!
//! The records of the budget simulator (its departments), the zone developer (its lots) and the lot developer (its
//! buildings) hold references to other serialized objects. The original writes such a reference as the object's
//! 64-bit id followed by its 32-bit class id, and the object's own bytes sit in the class's stream elsewhere in the
//! file. Those three records are read through [`RamSegment::with_original_references`], which encodes references that
//! way and keeps the id each reference carried, so the bytes of the simulator's own record can be compared with the
//! original's. The bodies of the referenced objects are other records (`crates/av-e2e/tests/original_save_records.rs`
//! compares the whole file). Not covered here: the building development simulator's growth developers and grids.

use crate::budget_simulator::BudgetSimulator;
use crate::tract_developer::{CLSID_TRACT_DEVELOPER, TractDeveloper};
use av_iface::*;
use av_testkit::RamSegment;
use persist::dbpf::DBPF;
use std::fs::File;
use std::rc::Rc;

/// Relative to the current directory, which cargo test sets to the package (no compile-time worktree path).
const FIXTURE: &str = "../../scenarios/fixtures/E2E-Big-City-10y.sc4";

/// Size of the serializer's object header in front of each simulator's own bytes.
const OBJECT_HEADER_LEN: usize = 16;

/// The class bytes of the record of type `type_id` in the original's save, after checking that the header's first
/// word is the record's total length.
fn original_record_body(type_id: u32) -> Vec<u8> {
    let mut f = File::open(FIXTURE).unwrap_or_else(|e| panic!("fixture {FIXTURE} is missing or unreadable: {e}"));
    let dbpf = DBPF::read(&mut f).expect("fixture is not a DBPF file");
    let entry = dbpf
        .entries
        .iter()
        .find(|e| e.tgi.type_id == type_id)
        .unwrap_or_else(|| panic!("fixture has no record of type {type_id:#010x}"));
    let bytes = dbpf.read_entry(&mut f, entry).expect("record unreadable");
    let total = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    assert_eq!(usize::try_from(total).unwrap(), bytes.len(), "header length word of {type_id:#010x}");
    bytes[OBJECT_HEADER_LEN..].to_vec()
}

/// Panics with the first differing offset and the bytes around it.
fn assert_same_bytes(what: &str, original: &[u8], written: &[u8]) {
    let first = original.iter().zip(written).position(|(a, b)| a != b);
    let at = first.or_else(|| (original.len() != written.len()).then_some(original.len().min(written.len())));
    if let Some(i) = at {
        let lo = i.saturating_sub(8);
        let around = |b: &[u8]| format!("{:02x?}", &b[lo.min(b.len())..(i + 8).min(b.len())]);
        panic!(
            "{what}: first difference at offset {i} (original {} bytes, written {} bytes)\n  original [{lo}..]: {}\n  written  [{lo}..]: {}",
            original.len(),
            written.len(),
            around(original),
            around(written)
        );
    }
}

/// Reads `original` into `obj`, writes `obj` back through the in-memory segment and returns the written bytes.
fn round_trip(obj: &dyn Serializable, type_id: u32, original: &[u8]) -> Vec<u8> {
    let seg = RamSegment::new();
    seg.set_record(type_id, 0, 1, original.to_vec());
    assert!(seg.read(obj, type_id, 0, 1), "the port's Read rejected the original's record {type_id:#010x}");
    assert!(seg.write(obj, type_id, 0, 2), "the port's Write failed for {type_id:#010x}");
    seg.record(type_id, 0, 2).expect("written record")
}

/// Behaviour: the tract developer's record from the original's save is read and written back unchanged.
/// Why: the original wrote version 3, the style index, the years counter, the one-style flag, the active styles and
/// the years between changes; a save the port writes must be readable by the original and vice versa.
#[test]
fn tract_developer_record_is_byte_identical_to_the_originals() {
    let original = original_record_body(CLSID_TRACT_DEVELOPER);
    let dev = TractDeveloper::new();
    let written = round_trip(&*dev, CLSID_TRACT_DEVELOPER, &original);
    assert_same_bytes("tract developer", &original, &written);
}

/// One test per simulator record of the original's save that holds no reference to another serialized object: the
/// record is read into a fresh object of the port and written back, and the bytes must equal the original's.
/// `with game data` gives the test a World whose `SL::spRM` holds the shipped archives, for classes whose Read loads
/// their exemplar (the ordinances, the port developers).
macro_rules! flat_record_tests {
    ($($test:ident: $what:literal, $ty:path, $clsid:path $(, with $data:ident data)?;)+) => {$(
        /// Behaviour: the record the original game wrote for this class is read and written back unchanged.
        /// Why: the original's Read and Write are mirror images, so its own record survives a load and a save byte for
        /// byte; any field the port reads or writes in another order, width or version breaks that, and the original
        /// then misreads a save the port wrote.
        #[test]
        fn $test() {
            $(let Some(_world) = $data() else { return };)?
            let original = original_record_body($clsid);
            let obj = <$ty>::new();
            let written = round_trip(&*obj, $clsid, &original);
            assert_same_bytes($what, &original, &written);
        }
    )+};
}

/// The English texts of the shipped locale archive, as the app hands them to `cSLString`: the LTEXT record's UTF-16
/// text after its character count and its 0x1000 marker.
struct EnglishTexts(std::path::PathBuf);

impl SLStringEnv for EnglishTexts {
    fn current_language(&self) -> u32 {
        0
    }
    fn get_ltext(
        &self,
        _rm: &std::rc::Rc<dyn PersistResourceManagerInterface>,
        key: &PersistResourceKey,
    ) -> Option<String> {
        let mut f = File::open(&self.0).ok()?;
        let dbpf = DBPF::read(&mut f).ok()?;
        let entry = dbpf.entries.iter().find(|e| {
            (e.tgi.type_id, e.tgi.group_id, e.tgi.instance_id) == (key.type_id, key.group_id, key.instance_id)
        })?;
        let b = dbpf.read_entry(&mut f, entry).ok()?;
        let count = usize::from(u16::from_le_bytes(b.get(..2)?.try_into().ok()?));
        if b.get(2..4)? != [0x00, 0x10] {
            return None;
        }
        let units: Vec<u16> = b[4..].as_chunks::<2>().0.iter().take(count).map(|c| u16::from_le_bytes(*c)).collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// The game World of a test, with the English texts installed until it is dropped.
struct GameWorld {
    _world: av_testkit::World,
}

impl Drop for GameWorld {
    fn drop(&mut self) {
        av_iface::prelude::ctx().set_sl_string_env(None);
    }
}

/// A World with the shipped game archives as `SL::spRM` and the English locale's texts (the language the original
/// wrote the save in), found as the game loads it (`English/SimCityLocale.dat`, or the Steam layout's root
/// `SimCityLocale.DAT`); fails when the locale is missing from an install. `None`, after saying why, when the game data
/// is not installed or the only locale is a Steam install in another language: the record then holds other texts than
/// the original's save.
fn game() -> Option<GameWorld> {
    let d = av_testkit::Dat::Game;
    if !d.installed() {
        eprintln!("skip: needs the game data: GameData is not installed (set AVENUE_GAMEDATA)");
        return None;
    }
    let locale = match av_testkit::Dat::english_locale() {
        Ok(path) => path,
        Err(e @ av_testkit::LocaleError::OtherLanguage { .. }) => {
            eprintln!("skip: {e}");
            return None;
        }
        Err(e) => panic!("needs the English locale: {e}"),
    };
    let w = av_testkit::World::builder().resources(d).dat_readers().build();
    av_iface::prelude::ctx().set_sl_string_env(Some(std::rc::Rc::new(EnglishTexts(locale))));
    Some(GameWorld { _world: w })
}

flat_record_tests! {
    weather_simulator_record_is_byte_identical_to_the_originals:
        "weather simulator", crate::weather_simulator::WeatherSimulator,
        crate::weather_simulator::CLSID_WEATHER_SIMULATOR;
    fire_plane_dispatch_source_record_is_byte_identical_to_the_originals:
        "fire plane dispatch source", crate::fire_plane_dispatch_source::FirePlaneDispatchSource,
        crate::fire_plane_dispatch_source::FIRE_PLANE_DISPATCH_SOURCE_CLSID;
    flora_simulator_record_is_byte_identical_to_the_originals:
        "flora simulator", crate::flora_simulator::FloraSimulator, crate::flora_simulator::CLSID_FLORA_SIMULATOR;
    industrial_simulator_record_is_byte_identical_to_the_originals:
        "industrial simulator", crate::industrial_simulator::IndustrialSimulator,
        crate::industrial_simulator::INDUSTRIAL_SIMULATOR_CLSID;
    airport_developer_record_is_byte_identical_to_the_originals:
        "airport developer", crate::airport_developer::AirportDeveloper,
        crate::airport_developer::CLSID_AIRPORT_DEVELOPER, with game data;
    seaport_developer_record_is_byte_identical_to_the_originals:
        "seaport developer", crate::seaport_developer::SeaportDeveloper,
        crate::seaport_developer::CLSID_SEAPORT_DEVELOPER, with game data;
    landfill_developer_record_is_byte_identical_to_the_originals:
        "landfill developer", crate::landfill_developer::LandfillDeveloper,
        crate::landfill_developer::CLSID_LANDFILL_DEVELOPER;
    wealth_requester_record_is_byte_identical_to_the_originals:
        "wealth requester", crate::prop_developer::WealthRequester, crate::prop_developer::CLSID_WEALTH_REQUESTER;
    ordinance_community_cpr_training_record_is_byte_identical_to_the_originals:
        "community CPR training ordinance", crate::ordinance_community_cpr_training::SC4OrdinanceCommunityCPRTraining,
        crate::ordinance_community_cpr_training::CLSID_ORDINANCE_COMMUNITY_CPR_TRAINING, with game data;
    ordinance_water_conservation_record_is_byte_identical_to_the_originals:
        "water conservation ordinance", crate::ordinance_water_conservation::SC4OrdinanceWaterConservation,
        crate::ordinance_water_conservation::CLSID_ORDINANCE_WATER_CONSERVATION, with game data;
    ordinance_landfill_gas_recovery_record_is_byte_identical_to_the_originals:
        "landfill gas recovery ordinance", crate::ordinance_landfill_gas_recovery::OrdinanceLandfillGasRecovery,
        crate::ordinance_landfill_gas_recovery::CLSID_ORDINANCE_LANDFILL_GAS_RECOVERY, with game data;
    ordinance_paper_reduction_act_record_is_byte_identical_to_the_originals:
        "paper reduction act ordinance", crate::ordinance_paper_reduction_act::SC4OrdinancePaperReductionAct,
        crate::ordinance_paper_reduction_act::CLSID_ORDINANCE_PAPER_REDUCTION_ACT, with game data;
    ordinance_free_clinics_record_is_byte_identical_to_the_originals:
        "free clinics ordinance", crate::ordinance_free_clinics::OrdinanceFreeClinics,
        crate::ordinance_free_clinics::CLSID_ORDINANCE_FREE_CLINICS, with game data;
    ordinance_trash_presort_record_is_byte_identical_to_the_originals:
        "trash presort ordinance", crate::ordinance_trash_presort::OrdinanceTrashPresort,
        crate::ordinance_trash_presort::CLSID_ORDINANCE_TRASH_PRESORT, with game data;
    ordinance_mandatory_smoke_detectors_record_is_byte_identical_to_the_originals:
        "mandatory smoke detectors ordinance", crate::ordinance_mandatory_smoke_detectors::SC4OrdinanceMandatorySmokeDetectors,
        crate::ordinance_mandatory_smoke_detectors::CLSID_ORDINANCE_MANDATORY_SMOKE_DETECTORS, with game data;
    ordinance_neighborhood_watch_record_is_byte_identical_to_the_originals:
        "neighborhood watch ordinance", crate::ordinance_neighborhoodwatch::OrdinanceNeighborhoodWatch,
        crate::ordinance_neighborhoodwatch::CLSID_ORDINANCE_NEIGHBORHOOD_WATCH, with game data;
    ordinance_tourist_promotion_record_is_byte_identical_to_the_originals:
        "tourist promotion ordinance", crate::ordinance_tourist_promotion::OrdinanceTouristPromotion,
        crate::ordinance_tourist_promotion::CLSID_ORDINANCE_TOURIST_PROMOTION, with game data;
    ordinance_junior_sports_league_record_is_byte_identical_to_the_originals:
        "junior sports league ordinance", crate::ordinance_junior_sports_league::OrdinanceJuniorSportsLeague,
        crate::ordinance_junior_sports_league::CLSID_ORDINANCE_JUNIOR_SPORTS_LEAGUE, with game data;
    ordinance_power_conservation_record_is_byte_identical_to_the_originals:
        "power conservation ordinance", crate::ordinance_power_conservation::SC4OrdinancePowerConservation,
        crate::ordinance_power_conservation::CLSID_ORDINANCE_POWER_CONSERVATION, with game data;
    ordinance_legalize_gambling_record_is_byte_identical_to_the_originals:
        "legalize gambling ordinance", crate::ordinance_legalize_gambling::OrdinanceLegalizeGambling,
        crate::ordinance_legalize_gambling::CLSID_ORDINANCE_LEGALIZE_GAMBLING, with game data;
    ordinance_carpool_incentive_record_is_byte_identical_to_the_originals:
        "carpool incentive ordinance", crate::ordinance_carpool_incentive::SC4OrdinanceCarpoolIncentive,
        crate::ordinance_carpool_incentive::CLSID_ORDINANCE_CARPOOL_INCENTIVE, with game data;
    ordinance_shuttle_service_record_is_byte_identical_to_the_originals:
        "shuttle service ordinance", crate::ordinance_shuttle_service::SC4OrdinanceShuttleService,
        crate::ordinance_shuttle_service::CLSID_ORDINANCE_SHUTTLE_SERVICE, with game data;
    ordinance_clean_air_record_is_byte_identical_to_the_originals:
        "clean air ordinance", crate::ordinance_clean_air::SC4OrdinanceCleanAir,
        crate::ordinance_clean_air::CLSID_ORDINANCE_CLEAN_AIR, with game data;
    ordinance_youth_curfew_record_is_byte_identical_to_the_originals:
        "youth curfew ordinance", crate::ordinance_youth_curfew::SC4OrdinanceYouthCurfew,
        crate::ordinance_youth_curfew::CLSID_ORDINANCE_YOUTH_CURFEW, with game data;
    ordinance_vehicle_emission_standard_record_is_byte_identical_to_the_originals:
        "vehicle emission standard ordinance", crate::ordinance_vehicle_emission_standard::SC4OrdinanceVehicleEmissionStandard,
        crate::ordinance_vehicle_emission_standard::CLSID_ORDINANCE_VEHICLE_EMISSION_STANDARD, with game data;
    ordinance_tire_recycling_record_is_byte_identical_to_the_originals:
        "tire recycling ordinance", crate::ordinance_tire_recycling::SC4OrdinanceTireRecycling,
        crate::ordinance_tire_recycling::CLSID_ORDINANCE_TIRE_RECYCLING, with game data;
    ordinance_nuclear_free_zone_record_is_byte_identical_to_the_originals:
        "nuclear free zone ordinance", crate::ordinance_nuclear_free_zone::SC4OrdinanceNuclearFreeZone,
        crate::ordinance_nuclear_free_zone::CLSID_ORDINANCE_NUCLEAR_FREE_ZONE, with game data;
    ordinance_pro_reading_campaign_record_is_byte_identical_to_the_originals:
        "pro reading campaign ordinance", crate::ordinance_pro_reading_campaign::OrdinanceProReadingCampaign,
        crate::ordinance_pro_reading_campaign::CLSID_ORDINANCE_PRO_READING_CAMPAIGN, with game data;
}

/// One reference as the original's record holds it: the object's id and its class id (a null reference is id 0).
type Reference = (u64, u32);

/// A little-endian cursor over an original record, to read the values the tests compare against without going through
/// the port's own reader.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Cursor { bytes, at: 0 }
    }
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let b = self.bytes[self.at..self.at + N].try_into().expect("record long enough");
        self.at += N;
        b
    }
    fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }
    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.take())
    }
    fn i64(&mut self) -> i64 {
        i64::from_le_bytes(self.take())
    }
    fn f32_bits(&mut self) -> u32 {
        self.u32()
    }
    /// A reference: the id, then the class id when the id is not 0.
    fn reference(&mut self) -> Reference {
        let id = u64::from_le_bytes(self.take());
        if id == 0 { (0, 0) } else { (id, self.u32()) }
    }
}

/// Reads the original's record into `obj` through a segment with the original's reference encoding, writes it back
/// through a segment of the same kind that remembers the ids the reads gave, and returns the bytes written and the
/// segment of the read (to see the references the read created).
fn round_trip_with_references(
    obj: &dyn Serializable,
    type_id: u32,
    original: &[u8],
    classes: &[(u32, av_testkit::ClassFactory)],
) -> (Vec<u8>, std::rc::Rc<RamSegment>) {
    let seg = RamSegment::with_original_references();
    for (clsid, factory) in classes {
        seg.register_class(*clsid, *factory);
    }
    seg.set_record(type_id, 0, 1, original.to_vec());
    assert!(seg.read(obj, type_id, 0, 1), "the port's Read rejected the original's record {type_id:#010x}");
    assert!(seg.write(obj, type_id, 0, 2), "the port's Write failed for {type_id:#010x}");
    let written = seg.record(type_id, 0, 2).expect("written record");
    (written, seg)
}

/// The budget simulator's record in the original's save, parsed by hand: the version, the funds figures, and the
/// departments (key and reference) in the order the record lists them.
struct BudgetHead {
    version: u16,
    total_funds: i64,
    total_funds_copy: i64,
    total_borrowed: i64,
    tax_income: i64,
    departments: Vec<(u32, Reference)>,
}

fn budget_head(record: &[u8]) -> BudgetHead {
    let mut c = Cursor::new(record);
    let version = c.u16();
    let (total_funds, total_funds_copy, total_borrowed, tax_income) = (c.i64(), c.i64(), c.i64(), c.i64());
    let n = c.u32();
    let departments = (0..n)
        .map(|_| {
            let key = c.u32();
            (key, c.reference())
        })
        .collect();
    BudgetHead { version, total_funds, total_funds_copy, total_borrowed, tax_income, departments }
}

fn new_department() -> Rc<dyn Serializable> {
    crate::department_budget::DepartmentBudget::new()
}

/// Behaviour: the budget simulator's record the original wrote (funds, departments, tax table, histories, bonds and
/// groups) is read and written back unchanged, and a second read of what was written gives the same funds and the
/// same department keys as the original's record holds.
/// Why: the original writes each department as a reference (id and class id) to a record of its own; a save the
/// port writes must carry the same references and the same figures, or the original loads another budget.
#[test]
fn budget_simulator_record_is_byte_identical_to_the_originals() {
    let Some(_world) = game() else { return };
    let original = original_record_body(0xe990be01);
    let head = budget_head(&original);
    assert!(head.version >= 4, "the fixture holds a budget record of a supported version");
    assert!(!head.departments.is_empty(), "the fixture's budget has departments");
    let classes: [(u32, av_testkit::ClassFactory); 1] =
        [(crate::department_budget::CLSID_DEPARTMENT_BUDGET, new_department)];
    let budget = BudgetSimulator::zeroed();
    let (written, seg) = round_trip_with_references(&*budget, 0xe990be01, &original, &classes);
    assert_same_bytes("budget simulator", &original, &written);

    assert_eq!(budget.total_funds(), head.total_funds);
    assert_eq!(budget.total_funds_copy(), head.total_funds_copy);
    assert_eq!(budget.total_borrowed(), head.total_borrowed);
    assert_eq!(budget.tax_income(), head.tax_income);
    let keys: Vec<u32> = budget.departments.borrow().keys().copied().collect();
    let mut want: Vec<u32> = head.departments.iter().map(|(k, _)| *k).collect();
    want.sort_unstable();
    assert_eq!(keys, want, "the departments the record lists, by key");
    let mut refs: Vec<Reference> = head.departments.iter().map(|(_, r)| *r).collect();
    refs.sort_unstable();
    refs.dedup();
    let mut created = seg.read_references();
    created.sort_unstable();
    assert_eq!(created, refs, "one department object per distinct reference");

    let again = BudgetSimulator::zeroed();
    let (rewritten, _) = round_trip_with_references(&*again, 0xe990be01, &written, &classes);
    assert_same_bytes("budget simulator (second round)", &written, &rewritten);
    assert_eq!(again.total_funds(), head.total_funds);
    assert_eq!(again.departments.borrow().keys().copied().collect::<Vec<u32>>(), want);
}

fn new_lot() -> Rc<dyn Serializable> {
    crate::lot::LotImpl::new_default()
}

/// Behaviour: the zone developer's record the original wrote (the lot grid, one reference per cell) is read and
/// written back unchanged; the lot grid has the original's size and the developer holds as many distinct lots as the
/// record has distinct references.
/// Why: a lot covering several cells is referenced from each of its cells; the port must write each reference with
/// the id the original gave the lot, or the original sees different lots on the grid.
#[test]
fn zone_developer_record_is_byte_identical_to_the_originals() {
    let original = original_record_body(crate::zone_developer::CLSID_ZONE_DEVELOPER);
    let mut c = Cursor::new(&original);
    assert_eq!(c.u16(), 1, "the original's record version");
    let (nx, nz) = (c.u32() as usize, c.u32() as usize);
    let grid: Vec<Vec<Reference>> = (0..nx).map(|_| (0..nz).map(|_| c.reference()).collect()).collect();
    let mut lots: Vec<Reference> = grid.iter().flatten().copied().filter(|r| r.0 != 0).collect();
    lots.sort_unstable();
    lots.dedup();
    assert!(!lots.is_empty(), "the fixture's zone developer holds lots");
    assert!(lots.iter().all(|r| r.1 == crate::lot::CLSID_LOT), "every referenced object is a lot: {lots:?}");

    let classes: [(u32, av_testkit::ClassFactory); 1] = [(crate::lot::CLSID_LOT, new_lot)];
    let dev = crate::zone_developer::ZoneDeveloper::new();
    let (written, seg) =
        round_trip_with_references(&*dev, crate::zone_developer::CLSID_ZONE_DEVELOPER, &original, &classes);
    assert_same_bytes("zone developer", &original, &written);

    assert_eq!(dev.lot_map.borrow().len(), nx);
    assert!(dev.lot_map.borrow().iter().all(|col| col.len() == nz));
    let filled = dev.lot_map.borrow().iter().flatten().filter(|l| l.is_some()).count();
    assert_eq!(filled, grid.iter().flatten().filter(|r| r.0 != 0).count(), "cells that hold a lot");
    assert_eq!(dev.lots.count.get() as usize, lots.len(), "distinct lots in the developer's list");
    let mut created = seg.read_references();
    created.sort_unstable();
    assert_eq!(created, lots, "one lot object per distinct reference");

    let again = crate::zone_developer::ZoneDeveloper::new();
    let (rewritten, _) =
        round_trip_with_references(&*again, crate::zone_developer::CLSID_ZONE_DEVELOPER, &written, &classes);
    assert_same_bytes("zone developer (second round)", &written, &rewritten);
    assert_eq!(again.lots.count.get() as usize, lots.len());
}

/// Behaviour: the lot developer's record the original wrote (terrain figures, the building list, the animation
/// cursor and the night flags) is read and written back unchanged; the developer holds the original's number of
/// buildings.
/// Why: the building list is saved as references to the building occupants; the port must keep their ids and order.
#[test]
fn lot_developer_record_is_byte_identical_to_the_originals() {
    let original = original_record_body(0xa990_bfe0);
    let mut c = Cursor::new(&original);
    assert_eq!(c.u16(), 1, "the original's record version");
    let vertices = c.i32();
    let (size_x, size_z) = (c.f32_bits(), c.f32_bits());
    let n = c.u32() as usize;
    let buildings: Vec<Reference> = (0..n).map(|_| c.reference()).collect();
    let (cursor, night_mode, lit) = (c.u32(), c.u8(), c.u8());
    assert!(buildings.iter().any(|r| r.0 != 0), "the fixture's lot developer holds buildings");
    let mut classes_seen: Vec<u32> = buildings.iter().filter(|r| r.0 != 0).map(|r| r.1).collect();
    classes_seen.sort_unstable();
    classes_seen.dedup();

    let dev = crate::lot_developer::LotDeveloper::new();
    let (written, seg) = round_trip_with_references(&*dev, 0xa990_bfe0, &original, &BUILDING_CLASSES);
    assert_same_bytes("lot developer", &original, &written);

    assert_eq!(dev.terrain_vertices_x(), vertices);
    assert_eq!(dev.terrain_size_x().to_bits(), size_x);
    assert_eq!(dev.terrain_size_z().to_bits(), size_z);
    assert_eq!(dev.buildings.borrow().len(), n);
    assert_eq!(
        dev.buildings.borrow().iter().filter(|b| b.is_some()).count(),
        buildings.iter().filter(|r| r.0 != 0).count()
    );
    assert_eq!(dev.buildings_cursor().unwrap_or(0), cursor as usize);
    assert_eq!((dev.night_change_mode(), u8::from(dev.buildings_lit())), (night_mode, lit));
    let mut distinct: Vec<Reference> = buildings.iter().copied().filter(|r| r.0 != 0).collect();
    distinct.sort_unstable();
    distinct.dedup();
    let mut created = seg.read_references();
    created.sort_unstable();
    assert_eq!(created, distinct, "one building object per distinct reference");
}

/// The class id of a building occupant, the class the lot developer's record refers to. The class itself lives in a
/// crate above this one, so the tests stand in a blank object that answers the building face and the serializer.
const CLSID_BUILDING_OCCUPANT: u32 = 0xa9bd_882d;

struct BlankBuilding;

impl Serializable for BlankBuilding {
    fn write(&self, _ostream: &dyn OStream) -> bool {
        true
    }
    fn read(&self, _istream: &dyn IStream) -> bool {
        true
    }
    framework::gzclsid! {
        return CLSID_BUILDING_OCCUPANT
    }
}

impl FakeBuildingOccupantInterface for BlankBuilding {}

impl Object for BlankBuilding {
    framework::interfaces! { BlankBuilding {
        dyn Serializable,
        dyn Object,
        dyn BuildingOccupantInterface,
    } }
}

fn new_building() -> Rc<dyn Serializable> {
    Rc::new(BlankBuilding)
}

/// The factories for the objects the lot developer's record refers to.
const BUILDING_CLASSES: [(u32, av_testkit::ClassFactory); 1] = [(CLSID_BUILDING_OCCUPANT, new_building)];
