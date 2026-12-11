//! `ReadSimulatorTunableValues`: the developer's exemplar properties.
use super::*;
use ::av_lib::property::{PropertyHelp, PropertyHolder};

fn holder() -> Rc<PropertyHolder> {
    PropertyHolder::new().into_rc()
}

fn read(h: &Rc<PropertyHolder>) -> Rc<GrowthDeveloper> {
    let d = GrowthDeveloper::new();
    *d.property_holder.borrow_mut() = Some(h.clone() as Rc<dyn PropertyHolderInterface>);
    d.read_simulator_tunable_values();
    d
}

/// Behaviour: an exemplar without thresholds uses 80 for the base value and both thresholds. Why: the original presets 80 before each read and copies the threshold into the decline threshold when that one is absent.
#[test]
fn absent_thresholds_default_to_eighty() {
    let d = read(&holder());
    assert_eq!((d.base_desirability.get(), d.desirability_threshold(), d.decline_threshold()), (80, 80, 80));
}

/// Behaviour: the decline threshold follows the growth threshold unless tuned on its own. Why: the original assigns it from the growth threshold when its property is missing.
#[test]
fn decline_threshold_follows_the_growth_threshold() {
    let h = holder();
    PropertyHelp::set_property_value_sint32(&*h, PROP_DESIRABILITY_THRESHOLD, 65);
    assert_eq!(read(&h).decline_threshold(), 65);
    PropertyHelp::set_property_value_sint32(&*h, PROP_F110, 40);
    let d = read(&h);
    assert_eq!((d.desirability_threshold(), d.decline_threshold()), (65, 40));
}

/// Behaviour: demand from displaced population is off unless the exemplar turns it on. Why: the original clears the flag before reading its property, so an exemplar without it leaves the feature off.
#[test]
fn population_demand_is_off_without_its_property() {
    assert_eq!(read(&holder()).demand_from_population_enabled(), 0);
}

/// Behaviour: the exemplar can turn demand from displaced population on. Why: the original reads the flag as a bool.
#[test]
fn population_demand_property_turns_it_on() {
    let h = holder();
    PropertyHelp::set_property_value_bool(&*h, PROP_F114, true);
    assert_eq!(read(&h).demand_from_population_enabled(), 1);
}

/// Behaviour: type, wealth and purpose come from the exemplar. Why: the original reads each as a byte into its own field.
#[test]
fn identity_bytes_are_read() {
    let h = holder();
    PropertyHelp::set_property_value_uint8(&*h, PROP_TYPE, 3);
    PropertyHelp::set_property_value_uint8(&*h, PROP_WEALTH, 2);
    PropertyHelp::set_property_value_uint8(&*h, PROP_PURPOSE, 6);
    PropertyHelp::set_property_value_uint32(&*h, PROP_SUB_TYPE, 0x3320);
    let d = read(&h);
    assert_eq!((d.get_type(), d.get_wealth(), d.get_purpose(), d.get_sub_type()), (3, 2, 6, 0x3320));
}

/// Behaviour: the density range is the first two bytes of its list. Why: the original copies entries 0 and 1 into the density bounds.
#[test]
fn density_range_is_read() {
    let h = holder();
    PropertyHelp::set_property_value_uint8_array(&*h, PROP_DENSITY_RANGE, &[2, 4]);
    let d = read(&h);
    assert_eq!((d.density_min(), d.density_max()), (2, 4));
}

/// Behaviour: only the supply caps the exemplar names change; the others keep their defaults. Why: the original reads each cap straight into the field without presetting it.
#[test]
fn supply_caps_change_only_when_present() {
    let h = holder();
    PropertyHelp::set_property_value_uint8(&*h, PROP_WATER_SUPPLY_CAP, 9);
    let d = read(&h);
    let caps = (d.get_power_supply_cap(), d.get_water_supply_cap(), d.get_fire_coverage_cap(), d.get_park_cap());
    assert_eq!(caps, (0, 9, 3, 6));
}

/// Behaviour: every density abandons at 0.2 unless the exemplar lists its own values. Why: the original stores 0.2 for densities 1 to 3 and then overwrites them from the property's three floats.
#[test]
fn abandonment_thresholds_default_and_override() {
    let t = |d: &GrowthDeveloper| [1u32, 2, 3].map(|k| d.get_abandonment_threshold(BuildingOccupant_DensityType(k)));
    assert_eq!(t(&read(&holder())), [0.2, 0.2, 0.2]);
    let h = holder();
    PropertyHelp::set_property_value_float32_array(&*h, PROP_ABANDONMENT_THRESHOLDS, &[0.1, 0.3, 0.5]);
    assert_eq!(t(&read(&h)), [0.1, 0.3, 0.5]);
}

/// Behaviour: style percentages are pairs of style and whole percent, stored as fractions. Why: the original multiplies the second number of each pair by 0.01.
#[test]
fn style_percentages_become_fractions() {
    let h = holder();
    PropertyHelp::set_property_value_uint32_array(&*h, PROP_STYLE_PERCENTAGES, &[11, 50, 12, 25]);
    let m = read(&h).get_style_percentages();
    let got: Vec<(u32, f32)> = m.iter().map(|(k, v)| (*k, v.0)).collect();
    assert_eq!(got, vec![(11, 50.0 * 0.01), (12, 25.0 * 0.01)]);
}

/// Behaviour: a missing stage curve still exists and gives zero share. Why: the original sizes the curve list from the count and fills each missing curve with the single point (0, 0).
#[test]
fn missing_stage_curves_are_flat_zero() {
    let h = holder();
    PropertyHelp::set_property_value_uint8(&*h, PROP_STAGE_CURVE_COUNT, 2);
    PropertyHelp::set_property_value_float32_array(&*h, PROP_STAGE_CURVE, &[0.0, 25.0]);
    let d = read(&h);
    let c = d.stage_curves_ref();
    assert_eq!(c.len(), 2);
    assert_eq!((curve_output(&c[0], 10.0), curve_output(&c[1], 10.0)), (25.0, 0.0));
}

/// Behaviour: a curve the exemplar no longer has is removed, and a present one is loaded. Why: the original deletes the curve object when the property is absent.
#[test]
fn curves_follow_the_presence_of_their_property() {
    let h = holder();
    PropertyHelp::set_property_value_float32_array(&*h, PROP_CURVE_FE0, &[0.0, 5.0]);
    let d = read(&h);
    assert!(d.crime_curve.borrow().is_some());
    assert!(d.park_curve.borrow().is_none());
    *d.property_holder.borrow_mut() = Some(holder() as Rc<dyn PropertyHolderInterface>);
    d.read_simulator_tunable_values();
    assert!(d.crime_curve.borrow().is_none());
}
