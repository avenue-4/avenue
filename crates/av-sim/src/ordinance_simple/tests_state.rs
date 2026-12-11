//! State, income and save tests of the base simple ordinance.
use super::*;
use av_testkit::api::FakeResidentialSimulatorInterface;
use av_testkit::{FakeSimulator, RamSegment, World};

/// A residential simulator that reports a fixed population.
struct FixedPopulation(i32);
impl Object for FixedPopulation {}
impl FakeResidentialSimulatorInterface for FixedPopulation {
    fn get_population(&self) -> i32 {
        self.0
    }
}

fn world_with_population(pop: i32) -> World {
    World::builder().no_resources().residential_sim(Rc::new(FixedPopulation(pop))).build()
}

fn filled() -> Rc<OrdinanceSimple> {
    let o = OrdinanceSimple::new();
    o.put_id(0x1234_5678);
    *o.name.borrow_mut() = EngineString::from_str("Clean Air");
    *o.description.borrow_mut() = EngineString::from_str("Filters the smoke");
    o.put_year_first_available(1925);
    o.put_chance_availability(0.25);
    o.put_enactment_income(-1000);
    o.put_retracment_income(400);
    o.put_monthly_constant_income(-75);
    o.put_monthly_income_factor(0.5);
    o.put_advisor_id(9);
    o.put_available(true);
    o.put_on(true);
    o.put_enabled(false);
    o.put_monthly_adjusted_income(-250);
    o.put_is_income_ordinance(true);
    o
}

/// Behaviour: a new ordinance is empty, off and disabled. Why: the constructor zeroes every field and the two strings.
#[test]
fn new_ordinance_is_zeroed() {
    let o = OrdinanceSimple::new();
    assert_eq!(o.get_id(), 0);
    assert!(o.get_name().as_str().is_empty());
    assert!(o.get_description().as_str().is_empty());
    assert_eq!(o.get_year_first_available(), 0);
    assert_eq!(o.get_enactment_income(), 0);
    assert_eq!(o.get_retracment_income(), 0);
    assert_eq!(o.get_monthly_constant_income(), 0);
    assert_eq!(o.get_monthly_adjusted_income(), 0);
    assert!(!o.is_available() && !o.is_on() && !o.is_enabled() && !o.is_income_ordinance());
}

/// Behaviour: the getters return what was loaded. Why: they are plain reads of the stored properties.
#[test]
fn getters_return_the_stored_values() {
    let o = filled();
    assert_eq!(o.get_id(), 0x1234_5678);
    assert_eq!(o.get_name().as_str(), "Clean Air");
    assert_eq!(o.get_description().as_str(), "Filters the smoke");
    assert_eq!(o.get_year_first_available(), 1925);
    assert!((o.get_chance_availability().0 - 0.25).abs() < f32::EPSILON);
    assert_eq!(o.get_enactment_income(), -1000);
    assert_eq!(o.get_retracment_income(), 400);
    assert_eq!(o.get_monthly_constant_income(), -75);
    assert!((o.get_monthly_income_factor() - 0.5).abs() < f32::EPSILON);
    assert_eq!(o.get_advisor_id(), 9);
    assert!(o.is_income_ordinance());
}

/// Behaviour: ids and years above the signed range read back as negative numbers. Why: the original returns the stored 32-bit value as a signed integer.
#[test]
fn year_and_advisor_are_signed_views() {
    let o = OrdinanceSimple::new();
    o.put_year_first_available(0xFFFF_FFFF);
    o.put_advisor_id(0x8000_0000);
    assert_eq!(o.get_year_first_available(), -1);
    assert_eq!(o.get_advisor_id(), i32::MIN);
}

/// Behaviour: the class id is the ordinance interface id. Why: the original answers the same constant from `GetCLSID`.
#[test]
fn class_id_is_the_ordinance_interface_id() {
    let o = OrdinanceSimple::new();
    assert_eq!(o.get_gzclsid(), 0x8bd4_fc74);
}

/// Behaviour: the key set on the ordinance is the one it keeps. Why: `SetKey` stores the exemplar key and answers true.
#[test]
fn set_key_stores_the_key() {
    let o = OrdinanceSimple::new();
    let k = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    assert!(Ordinance::set_key(&*o, &k));
    assert_eq!(o.key(), k);
}

/// Behaviour: an ordinance that is available but off is not "on". Why: `IsOn` is the available flag AND the on flag.
#[test]
fn is_on_needs_available_and_on() {
    let o = OrdinanceSimple::new();
    o.put_on(true);
    assert!(!o.is_on());
    o.put_available(true);
    assert!(o.is_on());
    o.put_on(false);
    assert!(!o.is_on());
}

/// Behaviour: turning on adds the absolute enactment income to the adjusted monthly income. Why: `SetOn` adds fabs(enactment) to the adjusted income.
#[test]
fn turning_on_adds_the_absolute_enactment_income() {
    let o = OrdinanceSimple::new();
    o.put_enactment_income(-500);
    o.put_monthly_adjusted_income(100);
    assert!(o.set_on(true));
    assert_eq!(o.get_monthly_adjusted_income(), 600);
    assert!(o.on());
}

/// Behaviour: turning off subtracts the absolute retracment income. Why: `SetOn` subtracts fabs(retracment) from the adjusted income, whatever its sign.
#[test]
fn turning_off_subtracts_the_absolute_retracment_income() {
    let o = OrdinanceSimple::new();
    o.put_on(true);
    o.put_retracment_income(-300);
    o.put_monthly_adjusted_income(600);
    assert!(o.set_on(false));
    assert_eq!(o.get_monthly_adjusted_income(), 300);
    assert!(!o.on());
    o.put_on(true);
    o.put_retracment_income(300);
    assert!(o.set_on(false));
    assert_eq!(o.get_monthly_adjusted_income(), 0);
}

/// Behaviour: asking for the state the ordinance is already in changes nothing. Why: `SetOn` returns early when the on flag equals the request.
#[test]
fn set_on_to_the_same_state_is_a_no_op() {
    let o = OrdinanceSimple::new();
    o.put_enactment_income(900);
    o.put_retracment_income(900);
    o.put_monthly_adjusted_income(5);
    assert!(o.set_on(false));
    assert_eq!(o.get_monthly_adjusted_income(), 5);
    o.put_on(true);
    assert!(o.set_on(true));
    assert_eq!(o.get_monthly_adjusted_income(), 5);
}

/// Behaviour: the adjusted income truncates toward zero after the float math. Why: `SetOn` computes in single precision and converts with a truncating cast.
#[test]
fn set_on_income_goes_through_single_precision() {
    let o = OrdinanceSimple::new();
    o.put_enactment_income(16_777_217);
    assert!(o.set_on(true));
    assert_eq!(o.get_monthly_adjusted_income(), 16_777_216);
}

/// Behaviour: setting availability zeroes the adjusted monthly income. Why: `SetAvailable` forwards to `ForceAvailable` and then clears the adjusted income.
#[test]
fn set_available_clears_the_adjusted_income() {
    let o = OrdinanceSimple::new();
    o.put_monthly_adjusted_income(777);
    assert!(o.set_available(true));
    assert!(o.is_available());
    assert_eq!(o.get_monthly_adjusted_income(), 0);
    o.put_monthly_adjusted_income(-3);
    assert!(o.set_available(false));
    assert!(!o.is_available());
    assert_eq!(o.get_monthly_adjusted_income(), 0);
}

/// Behaviour: the force calls change one field and leave the income alone. Why: `ForceAvailable`, `ForceOn` and `ForceMonthlyAdjustedIncome` are plain stores.
#[test]
fn force_calls_store_without_side_effects() {
    let o = OrdinanceSimple::new();
    o.put_monthly_adjusted_income(42);
    assert!(o.force_available(true));
    assert!(o.force_on(true));
    assert_eq!(o.get_monthly_adjusted_income(), 42);
    assert!(o.is_on());
    assert!(o.force_monthly_adjusted_income(-8));
    assert_eq!(o.get_monthly_adjusted_income(), -8);
    assert!(o.set_enabled(true));
    assert!(o.is_enabled());
}

/// Behaviour: the monthly income is population times factor plus the constant. Why: `GetCurrentMonthlyIncome` multiplies the residential population by the factor and adds the constant.
#[test]
fn monthly_income_is_population_times_factor_plus_constant() {
    let _w = world_with_population(1000);
    let o = OrdinanceSimple::new();
    o.put_monthly_income_factor(0.5);
    o.put_monthly_constant_income(20);
    assert_eq!(o.get_current_monthly_income(), 520);
}

/// Behaviour: the monthly income is truncated toward zero. Why: the original converts the float sum with a truncating cast, so 1.5 gives 1 and -1.5 gives -1.
#[test]
fn monthly_income_truncates_toward_zero() {
    let _w = world_with_population(3);
    let o = OrdinanceSimple::new();
    o.put_monthly_income_factor(0.5);
    assert_eq!(o.get_current_monthly_income(), 1);
    o.put_monthly_income_factor(-0.5);
    assert_eq!(o.get_current_monthly_income(), -1);
}

/// Behaviour: an empty city pays only the constant. Why: with zero residents the product is zero.
#[test]
fn monthly_income_with_no_residents_is_the_constant() {
    let _w = world_with_population(0);
    let o = OrdinanceSimple::new();
    o.put_monthly_income_factor(2.0);
    o.put_monthly_constant_income(-60);
    assert_eq!(o.get_current_monthly_income(), -60);
}

/// Behaviour: a simulation step stores the current income as the adjusted income. Why: Simulate copies `GetCurrentMonthlyIncome` into the adjusted field and answers true.
#[test]
fn simulate_stores_the_current_income() {
    let _w = world_with_population(200);
    let o = OrdinanceSimple::new();
    o.put_monthly_income_factor(0.25);
    o.put_monthly_constant_income(10);
    assert!(o.simulate());
    assert_eq!(o.get_monthly_adjusted_income(), 60);
}

fn world_in_year(year: i32) -> World {
    World::builder().no_resources().simulator(FakeSimulator::new().with_year(year).rc()).build()
}

/// Behaviour: a disabled ordinance never passes the conditions. Why: `CheckConditions` tests the enabled flag before it reads the simulator.
#[test]
fn conditions_fail_while_disabled() {
    let _w = world_in_year(2000);
    let o = OrdinanceSimple::new();
    o.put_year_first_available(1900);
    assert!(!o.check_conditions());
}

/// Behaviour: without a simulator the conditions fail. Why: `CheckConditions` answers false when the simulator global is null.
#[test]
fn conditions_fail_without_a_simulator() {
    let _w = World::builder().no_resources().build();
    let o = OrdinanceSimple::new();
    o.put_enabled(true);
    assert!(!o.check_conditions());
}

/// Behaviour: the ordinance becomes possible from its first year on. Why: `CheckConditions` compares the simulated year with the first available year.
#[test]
fn conditions_pass_from_the_first_year() {
    let o = OrdinanceSimple::new();
    o.put_enabled(true);
    o.put_year_first_available(1900);
    {
        let _w = world_in_year(1899);
        assert!(!o.check_conditions());
    }
    {
        let _w = world_in_year(1900);
        assert!(o.check_conditions());
    }
    {
        let _w = world_in_year(2100);
        assert!(o.check_conditions());
    }
}

/// Behaviour: the year compare is unsigned. Why: the original compares the two years as unsigned numbers, so a negative year passes.
#[test]
fn conditions_compare_the_year_unsigned() {
    let _w = world_in_year(-1);
    let o = OrdinanceSimple::new();
    o.put_enabled(true);
    o.put_year_first_available(3000);
    assert!(o.check_conditions());
}

/// Behaviour: Init marks the ordinance initialized and enabled, once. Why: Init returns early when already initialized, otherwise sets both flags and loads from the key.
#[test]
fn init_enables_once_and_shutdown_disables() {
    let _w = World::builder().no_resources().build();
    let o = OrdinanceSimple::new();
    assert!(o.init());
    assert!(o.initialized() && o.is_enabled());
    o.set_enabled(false);
    assert!(o.init());
    assert!(!o.is_enabled(), "a second Init does nothing");
    assert!(o.shutdown());
    assert!(!o.initialized() && !o.is_enabled());
}

/// Behaviour: Shutdown before Init leaves the enabled flag as it was. Why: Shutdown returns at once when the initialized flag is clear.
#[test]
fn shutdown_without_init_does_nothing() {
    let o = OrdinanceSimple::new();
    o.put_enabled(true);
    assert!(o.shutdown());
    assert!(o.is_enabled());
}

/// Behaviour: loading from a key with no exemplar fails and keeps the fields. Why: `FromData` stops when the resource manager has no such exemplar.
#[test]
fn from_data_without_an_exemplar_fails() {
    let _w = World::builder().no_resources().build();
    let o = filled();
    let k = PersistResourceKey { type_id: 0x6534_284a, group_id: 1, instance_id: 2 };
    assert!(!o.from_data(&k));
    assert_eq!(o.get_id(), 0x1234_5678);
    assert_eq!(o.get_name().as_str(), "Clean Air");
}

fn save(o: &OrdinanceSimple) -> Rc<RamSegment> {
    let seg = RamSegment::new();
    assert!(seg.write(o, 1, 2, 3));
    seg
}

fn load(seg: &RamSegment) -> Rc<OrdinanceSimple> {
    let b = OrdinanceSimple::new();
    assert!(seg.read(&*b, 1, 2, 3));
    b
}

/// Behaviour: saving writes version 4 first, then the initialized byte. Why: Write begins with the u16 version 4 and the initialized flag as one byte.
#[test]
fn write_starts_with_version_four() {
    let _w = World::builder().no_resources().build();
    let o = filled();
    o.put_initialized(true);
    let seg = save(&o);
    let bytes = seg.record(1, 2, 3).unwrap();
    assert_eq!(&bytes[..2], &4u16.to_le_bytes());
    assert_eq!(bytes[2], 1);
}

/// Behaviour: a saved ordinance loads back with every field. Why: Read takes the fields in the order Write puts them.
#[test]
fn save_round_trip_keeps_every_field() {
    let _w = World::builder().no_resources().build();
    let o = filled();
    let b = load(&save(&o));
    assert_eq!(b.get_id(), 0x1234_5678);
    assert_eq!(b.get_name().as_str(), "Clean Air");
    assert_eq!(b.get_description().as_str(), "Filters the smoke");
    assert_eq!(b.year_first_available(), 1925);
    assert!((b.chance_availability() - 0.25).abs() < f32::EPSILON);
    assert_eq!(
        (b.get_enactment_income(), b.get_retracment_income(), b.get_monthly_constant_income()),
        (-1000, 400, -75)
    );
    assert!((b.get_monthly_income_factor() - 0.5).abs() < f32::EPSILON);
    assert_eq!(b.get_advisor_id(), 9);
    assert_eq!(b.get_monthly_adjusted_income(), -250);
    assert!(b.is_income_ordinance());
}

/// Behaviour: the three flags are saved separately. Why: Write puts the available, on and enabled bytes one after the other and Read restores each.
#[test]
fn save_round_trip_keeps_each_flag_apart() {
    let _w = World::builder().no_resources().build();
    for (a, on, en) in [(true, false, false), (false, true, false), (false, false, true), (true, true, true)] {
        let o = OrdinanceSimple::new();
        o.put_available(a);
        o.put_on(on);
        o.put_enabled(en);
        let b = load(&save(&o));
        assert_eq!((b.available(), b.on(), b.enabled()), (a, on, en));
    }
}

/// Behaviour: a current-version save keeps the availability chance as written. Why: only versions before 4 hold the chance as a percent.
#[test]
fn version_four_chance_is_not_rescaled() {
    let _w = World::builder().no_resources().build();
    let o = OrdinanceSimple::new();
    o.put_chance_availability(50.0);
    let b = load(&save(&o));
    assert!((b.chance_availability() - 50.0).abs() < f32::EPSILON);
}

/// Behaviour: a version 3 save stores the chance as a percent that loads multiplied by 0.01. Why: Read scales the chance by 0.01 for versions below 4.
#[test]
fn version_three_chance_is_scaled_to_a_fraction() {
    let _w = World::builder().no_resources().build();
    let o = OrdinanceSimple::new();
    o.put_chance_availability(50.0);
    let seg = save(&o);
    let mut bytes = seg.record(1, 2, 3).unwrap();
    bytes[..2].copy_from_slice(&3u16.to_le_bytes());
    seg.set_record(1, 2, 3, bytes);
    let b = load(&seg);
    assert_eq!(b.chance_availability().to_bits(), (50.0f32 * 0.01f32).to_bits());
}

/// Behaviour: loading restores the initialized flag from the first byte. Why: Read sets the initialized flag from the stored byte.
#[test]
fn read_restores_the_initialized_flag() {
    let _w = World::builder().no_resources().build();
    let o = OrdinanceSimple::new();
    o.put_initialized(true);
    let b = load(&save(&o));
    assert!(b.initialized());
}
