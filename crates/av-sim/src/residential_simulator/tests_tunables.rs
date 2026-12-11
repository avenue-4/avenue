//! Tunables of the residential simulator: the department records (health and school), the nine
//! curves, the capacity divisors, and the population tunables with the ordinances' effects.
use super::tests_common::*;
use super::*;

/// The health property ids, in read order: base efficiency, funding vector, flat efficiency,
/// strike length, strike end threshold.
const HEALTH_IDS: [u32; 5] = [prop::HEALTH_F0, prop::HEALTH_F90_F4, prop::HEALTH_F8, prop::HEALTH_FC, prop::HEALTH_F10];

fn read_defaults() -> Rc<ResidentialSimulator> {
    let s = ResidentialSimulator::new();
    s.read_simulator_tunable_values();
    s
}

/// Behaviour: with no tunables exemplar, health and school keep the built-in settings: 60% base
/// efficiency, 120% funding ceiling, 20% flat efficiency, strikes of 10 days that end at 90%, 25%
/// default funding. Why: the original fills these in before it looks for the exemplar, and only
/// overrides what the exemplar defines.
#[test]
fn built_in_department_values_without_the_exemplar() {
    let _rm = install_without_tuning();
    let s = read_defaults();
    for (d, msg) in [(&s.health, 0x077a_ccd2u32), (&s.school, 0x077a_ccd0)] {
        let d = d.borrow();
        assert_eq!(d.base_efficiency, 0.6f32);
        assert_eq!(d.max_funding, 1.2f32);
        assert_eq!(d.flat_efficiency, 0.2f32);
        assert_eq!(d.strike_max_days, 10);
        assert_eq!(d.strike_end_threshold.0, 0.9f32);
        assert_eq!(d.default_funding, 0.25f32);
        assert_eq!(d.value_94, 100.0);
        assert_eq!(d.strike_message_type, msg);
        assert!(!d.on_strike);
        assert_eq!(d.strike_start_day, 0);
    }
}

/// Behaviour: the health strike message and the school strike message have different types.
/// Why: the original tags each department record with its own message type so that a strike of
/// one is never mistaken for the other.
#[test]
fn health_and_school_use_distinct_strike_messages() {
    let _rm = install_without_tuning();
    let s = read_defaults();
    assert_eq!(s.health.borrow().strike_message_type, 0x077a_ccd2);
    assert_eq!(s.school.borrow().strike_message_type, 0x077a_ccd0);
}

/// Behaviour: the built-in effectiveness curve of a department rises one-to-one up to 100% and then
/// slowly to 110% at 120%, and stays there. Why: the original builds it from the points (0,0),
/// (100,100), (120,110): extra funding beyond 100% is only half as effective.
#[test]
fn built_in_effectiveness_curve_rewards_overfunding_less() {
    let _rm = install_without_tuning();
    let s = read_defaults();
    let h = s.health.borrow();
    assert_exact(h.curve_18.get_output_value(0.0), 0.0);
    assert_exact(h.curve_18.get_output_value(50.0), 50.0);
    assert_exact(h.curve_18.get_output_value(100.0), 100.0);
    assert_exact(h.curve_18.get_output_value(110.0), 105.0);
    assert_exact(h.curve_18.get_output_value(120.0), 110.0);
    assert_exact(h.curve_18.get_output_value(500.0), 110.0);
}

/// Behaviour: the other two built-in department curves start at 20 for an unfunded department and
/// reach 100 at full funding. Why: the original uses (0,20),(100,100) for them, so a department
/// with no funding still works at 20%.
#[test]
fn built_in_floor_curves_start_at_twenty() {
    let _rm = install_without_tuning();
    let s = read_defaults();
    for d in [&s.health, &s.school] {
        let d = d.borrow();
        for c in [&d.curve_38, &d.curve_58] {
            assert_exact(c.get_output_value(0.0), 20.0);
            assert_exact(c.get_output_value(50.0), 60.0);
            assert_exact(c.get_output_value(100.0), 100.0);
            assert_exact(c.get_output_value(300.0), 100.0);
        }
    }
}

/// Behaviour: all nine extra curves start as the same rising curve as the department one. Why: the
/// original loops over nine slots and gives each the (0,0),(100,100),(120,110) points before the
/// exemplar is read.
#[test]
fn nine_extra_curves_start_with_the_default_points() {
    let _rm = install_without_tuning();
    let s = read_defaults();
    let curves = s.curves_400_ref();
    assert_eq!(curves.len(), 9);
    for c in curves.iter() {
        assert_exact(c.get_output_value(50.0), 50.0);
        assert_exact(c.get_output_value(120.0), 110.0);
    }
}

/// Behaviour: the radius scale is 0 until the exemplar sets it. Why: the original constructor
/// clears it and only the tunables, when found, give it 1.1.
#[test]
fn radius_scale_is_zero_without_the_exemplar() {
    let _rm = install_without_tuning();
    let s = read_defaults();
    assert_eq!(s.radius_scale(), 0.0);
}

/// Behaviour: an empty exemplar leaves the defaults of the capacity divisors (30 and 30), the
/// radius scale (1.1) and the two extra values (10 and 10). Why: the original writes these
/// defaults right before looking up each property.
#[test]
fn empty_exemplar_gives_the_documented_defaults() {
    let _rm = install_tuning();
    let s = read_defaults();
    assert_eq!(s.school_capacity_divisor(), 30);
    assert_eq!(s.hospital_capacity_divisor(), 30);
    assert_eq!(s.radius_scale(), 1.1f32);
    assert_eq!(s.value_560(), 10.0);
    assert_eq!(s.value_564(), 10.0);
    assert!(s.ids_528_ref().is_empty());
    assert!(s.ids_540_ref().is_empty());
}

/// Behaviour: the capacity divisors, radius scale and extra values come from the exemplar. Why:
/// designers can retune how many students or patients one building serves.
#[test]
fn exemplar_sets_divisors_radius_and_extras() {
    let rm = install_tuning();
    rm.set_u32(prop::F520, 45);
    rm.set_u32(prop::F524, 60);
    rm.set_f32(prop::F568, 2.5);
    rm.set_f32(prop::F560, 7.0);
    rm.set_f32(prop::F564, 8.0);
    let s = read_defaults();
    assert_eq!(s.school_capacity_divisor(), 45);
    assert_eq!(s.hospital_capacity_divisor(), 60);
    assert_eq!(s.radius_scale(), 2.5);
    assert_eq!(s.value_560(), 7.0);
    assert_eq!(s.value_564(), 8.0);
}

/// Behaviour: the two id lists are copied from the exemplar. Why: the original reads both unsigned
/// int vectors straight from the tunables.
#[test]
fn exemplar_sets_the_id_lists() {
    let rm = install_tuning();
    rm.set_u32s(prop::IDS_528, &[0x1500, 0x1501, 0x1502]);
    rm.set_u32s(prop::IDS_540, &[0x1512]);
    let s = read_defaults();
    assert_eq!(*s.ids_528_ref(), vec![0x1500, 0x1501, 0x1502]);
    assert_eq!(*s.ids_540_ref(), vec![0x1512]);
}

/// Behaviour: percentages in the exemplar are stored as whole numbers: a base efficiency of 50
/// becomes 0.5, and a flat efficiency of 30 becomes the f32 just below 0.3. Why: the original
/// multiplies them by the f32 constant 0.01 as it reads them. 30 * 0.01f32 (bits 0x3e999999) differs
/// from 30.0 / 100.0 (bits 0x3e99999a), so this pins multiplication, not division.
#[test]
fn percentages_are_scaled_by_one_hundredth() {
    let rm = install_tuning();
    rm.set_f32(prop::HEALTH_F0, 50.0);
    rm.set_f32(prop::HEALTH_F8, 30.0);
    let s = read_defaults();
    let h = s.health.borrow();
    assert_exact(h.base_efficiency, 0.5);
    assert_exact(h.flat_efficiency, f32::from_bits(0x3e99_9999));
}

/// Behaviour: the funding pair (default, ceiling) is stored as one vector in percent: [40, 120]
/// gives a 40% default and a 120% ceiling. Why: the original reads the first two floats of the
/// vector and scales both by the f32 constant 0.01. Both results sit one ulp below what a division
/// by 100 would give (0x3ecccccc vs 0x3ecccccd, 0x3f999999 vs 0x3f99999a).
#[test]
fn funding_vector_gives_default_and_ceiling() {
    let rm = install_tuning();
    rm.set_f32s(prop::SCHOOL_F90_F4, &[40.0, 120.0, 0.0, 0.0]);
    let s = read_defaults();
    let d = s.school.borrow();
    assert_exact(d.default_funding, f32::from_bits(0x3ecc_cccc));
    assert_exact(d.max_funding, f32::from_bits(0x3f99_9999));
}

/// Behaviour: strike length and strike end threshold come from the exemplar: 7 days and 80%. Why:
/// the original reads the day count as a signed integer and the threshold as a percentage.
#[test]
fn strike_length_and_threshold_come_from_the_exemplar() {
    let rm = install_tuning();
    rm.set_i32(prop::HEALTH_FC, 7);
    rm.set_f32(prop::HEALTH_F10, 80.0);
    let s = read_defaults();
    let h = s.health.borrow();
    assert_eq!(h.strike_max_days, 7);
    assert_exact(h.strike_end_threshold.0, 80.0f32 * 0.01);
}

/// Behaviour: the health tunables do not touch the school record, and the other way around. Why:
/// the original reads two separate property sets, one per department.
#[test]
fn health_and_school_tunables_are_independent() {
    let rm = install_tuning();
    for (i, id) in HEALTH_IDS.iter().enumerate() {
        if i == 1 {
            rm.set_f32s(*id, &[10.0, 20.0]);
        } else if i == 3 {
            rm.set_i32(*id, 3);
        } else {
            rm.set_f32(*id, 90.0);
        }
    }
    let s = read_defaults();
    let sch = s.school.borrow();
    assert_eq!(sch.base_efficiency, 0.6f32);
    assert_eq!(sch.max_funding, 1.2f32);
    assert_eq!(sch.flat_efficiency, 0.2f32);
    assert_eq!(sch.strike_max_days, 10);
    assert_eq!(sch.strike_end_threshold.0, 0.9f32);
    drop(sch);
    let h = s.health.borrow();
    assert_eq!(h.strike_max_days, 3);
    assert_exact(h.max_funding, 0.01f32 * 20.0);
    // The same properties on the school side reach the school record only.
    drop(h);
    let rm2 = install_tuning();
    rm2.set_i32(prop::SCHOOL_FC, 4);
    let s2 = read_defaults();
    assert_eq!(s2.school.borrow().strike_max_days, 4);
    assert_eq!(s2.health.borrow().strike_max_days, 10);
}

/// Behaviour: a curve in the exemplar replaces the department's built-in curve. Why: the original
/// loads each of the three curves of a department from its own property, if present.
#[test]
fn exemplar_curve_replaces_the_built_in_one() {
    let rm = install_tuning();
    rm.set_f32s(prop::HEALTH_CURVE_18, &[0.0, 0.0, 100.0, 50.0]);
    let s = read_defaults();
    let h = s.health.borrow();
    assert_exact(h.curve_18.get_output_value(100.0), 50.0);
    assert_exact(h.curve_18.get_output_value(50.0), 25.0);
    // The curves with no property keep the built-in points.
    assert_exact(h.curve_38.get_output_value(0.0), 20.0);
    assert_exact(s.school.borrow().curve_18.get_output_value(100.0), 100.0);
}

/// Behaviour: the extra curves are read from consecutive property ids, one each, so setting only
/// the last one changes only the ninth curve. Why: the original adds the loop index to the first
/// curve id for each of the nine slots.
#[test]
fn extra_curves_read_consecutive_properties() {
    let rm = install_tuning();
    rm.set_f32s(prop::CURVES_400 + 8, &[0.0, 0.0, 100.0, 10.0]);
    let s = read_defaults();
    let curves = s.curves_400_ref();
    assert_exact(curves[8].get_output_value(100.0), 10.0);
    assert_exact(curves[0].get_output_value(100.0), 100.0);
    assert_exact(curves[7].get_output_value(100.0), 100.0);
}

/// Behaviour: reading the tunables again discards a strike in progress. Why: the original clears
/// the strike flag and the strike start day of both departments every time it fills the records.
#[test]
fn reading_the_tunables_clears_strikes() {
    let _rm = install_without_tuning();
    let s = ResidentialSimulator::new();
    s.health.borrow_mut().on_strike = true;
    s.health.borrow_mut().strike_start_day = 99;
    s.school.borrow_mut().on_strike = true;
    s.read_simulator_tunable_values();
    assert!(!s.health.borrow().on_strike);
    assert_eq!(s.health.borrow().strike_start_day, 0);
    assert!(!s.school.borrow().on_strike);
}

// ---- population tunables ----

fn read_population() -> (Rc<ResidentialSimulator>, PopulationTunableValues, bool) {
    let s = ResidentialSimulator::new();
    let mut v = PopulationTunableValues::default();
    let found = s.read_tunable_population_values(&mut v);
    (s, v, found)
}

/// Behaviour: without the exemplar the population tunables are the built-in ones: losses of 1, new
/// residents aged 25, 30 and 35, reset age 40, keep factors of 70%, gains of 4, 6 and 8 for both EQ
/// and HQ, and no buzzards; the call answers false. Why: the original stores these defaults first
/// and only the exemplar overrides them.
#[test]
fn population_defaults_without_the_exemplar() {
    let _rm = install_without_tuning();
    let (s, v, found) = read_population();
    assert!(!found);
    assert_eq!(v.eq_loss, 1.0);
    assert_eq!(v.hq_loss_base, 1.0);
    assert_eq!((v.new_age_wealth1, v.new_age_wealth2, v.new_age_wealth3), (25, 30, 35));
    assert_eq!(v.reset_age, 40);
    assert_eq!(v.eq_keep_factor.0, 0.7f32);
    assert_eq!(v.hq_keep_factor.0, 0.7f32);
    assert_eq!((v.eq_gain_wealth1, v.eq_gain_wealth2, v.eq_gain_wealth3), (4.0, 6.0, 8.0));
    assert_eq!((v.hq_gain_wealth1, v.hq_gain_wealth2, v.hq_gain_wealth3), (4.0, 6.0, 8.0));
    assert_eq!(v.buzzard_hq_threshold, 0.0);
    assert_eq!(v.buzzard_altitude_offset, 0.0);
    assert_eq!(v.buzzard_altitude_range, 0.0);
    assert_eq!(v.buzzard_chance, 0.0);
    assert!(s.population_tunables_read());
}

/// Behaviour: with the exemplar present the call answers true and the flag "tunables read" is set.
/// Why: the original returns the result of the resource lookup and always marks the tunables read.
#[test]
fn population_read_reports_the_exemplar() {
    let _rm = install_tuning();
    let (s, _v, found) = read_population();
    assert!(found);
    assert!(s.population_tunables_read());
}

/// Behaviour: exemplar values override the loss, gain and keep-factor defaults. Why: the original
/// reads each of them from its own property, keeping the default when absent.
#[test]
fn population_values_come_from_the_exemplar() {
    let rm = install_tuning();
    rm.set_f32(population_prop::F0, 2.0);
    rm.set_f32(population_prop::F4, 3.0);
    rm.set_f32(population_prop::F18, 5.0);
    rm.set_f32(population_prop::F2C, 9.0);
    rm.set_f32(population_prop::F10, 50.0);
    rm.set_u8(population_prop::FE, 55);
    let (_s, v, _) = read_population();
    assert_eq!(v.eq_loss, 2.0);
    assert_eq!(v.hq_loss_base, 3.0);
    assert_eq!(v.eq_gain_wealth1, 5.0);
    assert_eq!(v.eq_gain_wealth2, 6.0);
    assert_eq!(v.hq_gain_wealth3, 9.0);
    assert_exact(v.eq_keep_factor.0, 50.0f32 * 0.01);
    assert_eq!(v.hq_keep_factor.0, 0.7f32);
    assert_eq!(v.reset_age, 55);
}

/// Behaviour: the buzzard settings come from the exemplar and are zero otherwise. Why: buzzards
/// only appear in a city whose tunables define a threshold and a chance.
#[test]
fn buzzard_settings_come_from_the_exemplar() {
    let rm = install_tuning();
    rm.set_f32(population_prop::F30, 20.0);
    rm.set_f32(population_prop::F3C, 0.5);
    let (_s, v, _) = read_population();
    assert_eq!(v.buzzard_hq_threshold, 20.0);
    assert_eq!(v.buzzard_chance, 0.5);
    assert_eq!(v.buzzard_altitude_offset, 0.0);
    assert_eq!(v.buzzard_altitude_range, 0.0);
}

/// Behaviour: the built-in population curves map 0 to 0 and 32000 to 100, in a straight line. Why:
/// the original starts each of the three curves with these two points before applying the
/// exemplar's own points.
#[test]
fn population_curves_default_to_a_straight_line() {
    let _rm = install_tuning();
    let (_s, v, _) = read_population();
    for c in [&v.curve_40, &v.curve_60, &v.curve_80] {
        assert_exact(c.get_output_value(0.0), 0.0);
        assert_exact(c.get_output_value(16_000.0), 50.0);
        assert_exact(c.get_output_value(32_000.0), 100.0);
    }
}

/// Behaviour: a curve in the exemplar replaces the straight line for that curve only. Why: each of
/// the three curves is loaded from its own property.
#[test]
fn population_curve_from_the_exemplar() {
    let rm = install_tuning();
    rm.set_f32s(population_prop::CURVE_60, &[0.0, 0.0, 1000.0, 100.0]);
    let (_s, v, _) = read_population();
    assert_exact(v.curve_60.get_output_value(500.0), 50.0);
    // The built-in curve's slope is (100 - 0) / (32000 - 0) in f32; the output is (500 - 0) * slope + 0.
    assert_exact(v.curve_40.get_output_value(500.0), 500.0f32 * (100.0f32 / 32_000.0));
}

fn effect(population_factor: f32) -> OrdinanceEffects {
    OrdinanceEffects { population_factor, ..OrdinanceEffects::default() }
}

/// Behaviour: the population factors of the second ordinance set multiply the EQ loss. Why: the
/// original multiplies the factors of each active ordinance together, then scales the first loss
/// value by that product.
#[test]
fn ordinance_set_b_scales_the_eq_loss() {
    let _rm = install_without_tuning();
    let s = ResidentialSimulator::new();
    *s.ordinance_effects_2b8_mut() = vec![effect(0.5), effect(0.5)];
    let mut v = PopulationTunableValues::default();
    s.read_tunable_population_values(&mut v);
    assert_exact(v.eq_loss, (1.0f32 * 0.5 * 0.5) * 1.0);
    assert_eq!(v.hq_loss_base, 1.0);
}

/// Behaviour: the population factors of the first ordinance set multiply the HQ loss. Why: same as
/// for the EQ loss, with the other list.
#[test]
fn ordinance_set_a_scales_the_hq_loss() {
    let _rm = install_without_tuning();
    let s = ResidentialSimulator::new();
    *s.ordinance_effects_2a0_mut() = vec![effect(2.0), effect(1.5)];
    let mut v = PopulationTunableValues::default();
    s.read_tunable_population_values(&mut v);
    assert_exact(v.hq_loss_base, (1.0f32 * 2.0 * 1.5) * 1.0);
    assert_eq!(v.eq_loss, 1.0);
}

/// Behaviour: the ordinance product multiplies the exemplar's loss, not the built-in one. Why: the
/// original applies the products after reading the exemplar.
#[test]
fn ordinance_product_applies_on_top_of_the_exemplar() {
    let rm = install_tuning();
    rm.set_f32(population_prop::F0, 4.0);
    let s = ResidentialSimulator::new();
    *s.ordinance_effects_2b8_mut() = vec![effect(0.5)];
    let mut v = PopulationTunableValues::default();
    s.read_tunable_population_values(&mut v);
    assert_exact(v.eq_loss, (1.0f32 * 0.5) * 4.0);
}

/// Behaviour: with no active ordinance the losses are not changed. Why: the original's product of
/// an empty list is 1.
#[test]
fn no_ordinances_leave_the_losses_alone() {
    let rm = install_tuning();
    rm.set_f32(population_prop::F0, 1.5);
    rm.set_f32(population_prop::F4, 2.5);
    let (_s, v, _) = read_population();
    assert_eq!(v.eq_loss, 1.5);
    assert_eq!(v.hq_loss_base, 2.5);
}
