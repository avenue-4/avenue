//! Fire crew geometry and bookkeeping: the city clamp, registration translations, the hose transform arithmetic, competence and constants.
use super::*;

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

fn clamped(cx: i32, cz: i32, x: f32, z: f32) -> (f32, f32) {
    let mut v = v3(x, 5.0, z);
    SimFireCrew::clamp_to_cells(cx, cz, &mut v);
    assert_eq!(v.y, 5.0, "height is never touched");
    (v.x, v.z)
}

/// Behaviour: a position inside the city is left alone. Why: the original only changes x and z when they leave [0, cells * 16).
#[test]
fn clamp_inside_unchanged() {
    assert_eq!(clamped(64, 64, 100.0, 200.0), (100.0, 200.0));
}

/// Behaviour: negative coordinates become zero. Why: the original sets them to 0.
#[test]
fn clamp_negative_to_zero() {
    assert_eq!(clamped(64, 64, -3.5, -0.001), (0.0, 0.0));
}

/// Behaviour: a coordinate past the far edge becomes the edge minus one. Why: the limit is cells * 16 and the original stores limit - 1.
#[test]
fn clamp_past_edge() {
    assert_eq!(clamped(64, 32, 5000.0, 5000.0), (1023.0, 511.0));
}

/// Behaviour: a coordinate exactly on the far edge is pulled in. Why: the original compares with greater-or-equal.
#[test]
fn clamp_exactly_on_edge() {
    assert_eq!(clamped(4, 4, 64.0, 64.0), (63.0, 63.0));
}

/// Behaviour: the largest value below the edge stays. Why: it is under the limit.
#[test]
fn clamp_just_below_edge() {
    assert_eq!(clamped(4, 4, 63.5, 63.5), (63.5, 63.5));
}

/// Behaviour: zero is a valid coordinate. Why: only values below zero are changed.
#[test]
fn clamp_zero_stays() {
    assert_eq!(clamped(4, 4, 0.0, 0.0), (0.0, 0.0));
}

/// Behaviour: x and z use their own cell counts. Why: the original reads the city's x count for x and its z count for z.
#[test]
fn clamp_axes_independent() {
    assert_eq!(clamped(2, 8, 100.0, 100.0), (31.0, 100.0));
    assert_eq!(clamped(8, 2, 100.0, 100.0), (100.0, 31.0));
}

/// Behaviour: one axis can clamp up while the other clamps down. Why: the axes are handled separately.
#[test]
fn clamp_mixed_axes() {
    assert_eq!(clamped(4, 4, -1.0, 99.0), (0.0, 63.0));
}

/// Behaviour: NaN is left as it is. Why: both comparisons are false for NaN, so no branch assigns.
#[test]
fn clamp_nan_unchanged() {
    let mut v = v3(f32::NAN, 0.0, f32::NAN);
    SimFireCrew::clamp_to_cells(4, 4, &mut v);
    assert!(v.x.is_nan() && v.z.is_nan());
}

/// Behaviour: a city of a single cell has a 16-unit extent. Why: the limit is cells * 16, giving 15 as the highest coordinate.
#[test]
fn clamp_single_cell_city() {
    assert_eq!(clamped(1, 1, 20.0, 16.0), (15.0, 15.0));
}

/// Behaviour: with no city installed the clamp does nothing. Why: the original returns when the city is missing.
#[test]
fn clamp_to_city_bounds_without_city_is_noop() {
    ctx().set_city(None);
    let mut v = v3(-5.0, 1.0, 99999.0);
    SimFireCrew::clamp_to_city_bounds(&mut v);
    assert_eq!((v.x, v.z), (-5.0, 99999.0));
}

/// Behaviour: no table entry leaves the translations as they are. Why: the original only rewrites the vector when the key was found.
#[test]
fn reg_translations_not_found_keeps_old() {
    let crew = SimFireCrew::default();
    crew.reg_translations.borrow_mut().push(v3(1.0, 2.0, 3.0));
    crew.set_reg_translations(None);
    assert_eq!(crew.reg_translations.borrow().len(), 1);
}

/// Behaviour: found transforms replace the old list with their first three floats. Why: the original clears the vector and appends one position per transform.
#[test]
fn reg_translations_replace_with_positions() {
    let crew = SimFireCrew::default();
    crew.reg_translations.borrow_mut().push(v3(9.0, 9.0, 9.0));
    crew.set_reg_translations(Some(&[[1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0], [4.0, 5.0, 6.0, 7.0, 7.0, 7.0, 7.0]]));
    let got: Vec<[f32; 3]> = crew.reg_translations.borrow().iter().map(|p| [p.x, p.y, p.z]).collect();
    assert_eq!(got, vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
}

/// Behaviour: an empty found list empties the translations. Why: the vector is cleared when the key is found, even with no frames.
#[test]
fn reg_translations_empty_found_clears() {
    let crew = SimFireCrew::default();
    crew.reg_translations.borrow_mut().push(v3(9.0, 9.0, 9.0));
    crew.set_reg_translations(Some(&[]));
    assert!(crew.reg_translations.borrow().is_empty());
}

/// Behaviour: storing the competence percentage does not change the competence level. Why: the original just copies the value.
#[test]
fn set_competence_keeps_level() {
    let crew = SimFireCrew::new(None);
    assert_eq!(crew.competence_level(), 1);
    crew.set_competence(&Percentage(0.75));
    assert_eq!(crew.competence(), Percentage(0.75));
    assert_eq!(crew.competence_level(), 1);
}

/// Behaviour: a new crew starts at competence level 1 with its fire and toxic filters, and no truck when none is given. Why: the constructor sets the level to 1 and creates both occupant filters.
#[test]
fn new_crew_defaults() {
    let crew = SimFireCrew::new(None);
    assert_eq!(crew.competence_level(), 1);
    assert!(crew.truck.borrow().is_none());
    assert!(crew.fire_filter.borrow().is_some());
    assert!(crew.toxic_filter.borrow().is_some());
}

/// Behaviour: the hose level is 2 or 3 for ordinary crews and 1 for level 2. Why: the original passes `level != 2 ? (b | 2) : 1`.
#[test]
fn hose_level_by_competence() {
    let crew = SimFireCrew::new(None);
    crew.put_competence_level(1);
    assert_eq!(crew.hose_level(false), 2);
    assert_eq!(crew.hose_level(true), 3);
    crew.put_competence_level(2);
    assert_eq!(crew.hose_level(false), 1);
    assert_eq!(crew.hose_level(true), 1);
    crew.put_competence_level(0);
    assert_eq!(crew.hose_level(true), 3);
}

fn ident() -> Transform {
    identity_transform()
}

/// Behaviour: the identity model transform adds the registration vector to the target position. Why: the rotated vector times scale 1 is the vector itself, plus the target's old position.
#[test]
fn hose_apply_identity() {
    let mut t = ident();
    t.trans_scale = [10.0, 20.0, 30.0, 1.0];
    SimFireCrew::apply_water_hose_transform(&mut t, &ident(), v3(1.0, 2.0, 3.0));
    assert_eq!(&t.trans_scale[..3], &[11.0, 22.0, 33.0]);
}

/// Behaviour: the model's translation is added too. Why: the original adds the model translation to the target before adding the rotated vector.
#[test]
fn hose_apply_adds_model_translation() {
    let mut t = ident();
    let mut m = ident();
    m.trans_scale = [100.0, 200.0, 300.0, 1.0];
    SimFireCrew::apply_water_hose_transform(&mut t, &m, v3(1.0, 1.0, 1.0));
    assert_eq!(&t.trans_scale[..3], &[101.0, 201.0, 301.0]);
}

/// Behaviour: the model's scale multiplies the rotated vector only. Why: the original multiplies the rotated vector by the scale and then adds the translations.
#[test]
fn hose_apply_scale_multiplies_vector_only() {
    let mut t = ident();
    let mut m = ident();
    m.trans_scale = [10.0, 0.0, 0.0, 2.0];
    SimFireCrew::apply_water_hose_transform(&mut t, &m, v3(1.0, 2.0, 3.0));
    assert_eq!(&t.trans_scale[..3], &[12.0, 4.0, 6.0]);
}

/// Behaviour: the model rotation turns the vector. Why: the original multiplies each rotation row with the vector.
#[test]
fn hose_apply_rotation() {
    let mut t = ident();
    let mut m = ident();
    // 90 degrees about y: x' = z, z' = -x
    m.rot.rows = [v3(0.0, 0.0, 1.0), v3(0.0, 1.0, 0.0), v3(-1.0, 0.0, 0.0)];
    SimFireCrew::apply_water_hose_transform(&mut t, &m, v3(1.0, 2.0, 3.0));
    assert_eq!(&t.trans_scale[..3], &[3.0, 2.0, -1.0]);
}

/// Behaviour: applying marks the target changed: flag bit 0 is set and the counter goes up by two. Why: the original raises the flag and increments the counter once per component update, twice in all.
#[test]
fn hose_apply_updates_flag_and_counter() {
    let mut t = ident();
    t.generation = 7;
    t.flags = 0x10;
    SimFireCrew::apply_water_hose_transform(&mut t, &ident(), v3(0.0, 0.0, 0.0));
    assert_eq!(t.flags, 0x11);
    assert_eq!(t.generation, 9);
}

/// Behaviour: the counter wraps instead of overflowing. Why: it is a plain byte-sized counter that rolls over.
#[test]
fn hose_apply_counter_wraps() {
    let mut t = ident();
    t.generation = 0xff;
    SimFireCrew::apply_water_hose_transform(&mut t, &ident(), v3(0.0, 0.0, 0.0));
    assert_eq!(t.generation, 1);
}

/// Behaviour: the model transform is not modified. Why: only the target is written.
#[test]
fn hose_apply_leaves_model_alone() {
    let mut t = ident();
    let mut m = ident();
    m.trans_scale = [1.0, 2.0, 3.0, 4.0];
    SimFireCrew::apply_water_hose_transform(&mut t, &m, v3(5.0, 6.0, 7.0));
    assert_eq!(m.trans_scale, [1.0, 2.0, 3.0, 4.0]);
}

/// Behaviour: the per-competence tables have the three entries the original defines and level 3 reuses the sputter effects. Why: the original's tables are indexed by the competence level 0..2.
#[test]
fn effect_tables() {
    assert_eq!(K_FOAM_STREAM_EFFECT_NAME, ["foam_stream", "foam_stream", "foam_sputter"]);
    assert_eq!(K_WATER_STREAM_EFFECT_NAME, ["water_stream", "water_stream", "water_sputter"]);
    assert_eq!(K_REG_POINT_NAME, "regpoint01");
    assert_eq!(K_COMPETENCE_SOUND_IDS.len(), 3);
}
