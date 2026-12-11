//! Expected values cover the constructor, starting a load, refocusing a load onto a new view location, the tunable defaults when the resource manager cannot find the instance, and expanding the load rect with f258 at zero.
use super::*;

/// Reads the tunable values. The exemplar instance is looked up at base `0x0b579c20`, offset by `f278` when that is in 1..=3.
/// Properties are read from `0x0b579c20` (f158), `0x0b579c21..=0x0b579c26` (curves[0..6]), `0x0b579c28` (f240), `0x0b579c29` (f258), `0x0b579c2a` (f270), and `0x0b579c2b` (f274, clamped at 0.0).
#[test]
fn read_tunable_values_uses_original_ids() {
    use ::av_lib::property::PropertyHelp;
    use ::av_lib::sc_res_exemplar::ResExemplar;

    let mut l = ModelBackgroundLoader::new();
    for (mode, expected_inst) in
        [(0u32, 0x0b57_9c20u32), (1, 0x0b57_9c21), (2, 0x0b57_9c22), (3, 0x0b57_9c23), (4, 0x0b57_9c20)]
    {
        l.tunables_mode = mode;
        assert_eq!(l.tunables_instance(), expected_inst, "tunables_instance for mode {mode}");
    }

    l.set_default_tunables();
    let ex = ResExemplar::new();
    let h = ex.as_isc_property_holder().expect("exemplar property holder");
    PropertyHelp::set_property_value_bool(&*h, 0x0b57_9c20, false);
    for i in 0..6u32 {
        let y = 10.0 * (i + 1).to_f32_lossy();
        PropertyHelp::set_property_value_float32_array(&*h, 0x0b57_9c21 + i, &[0.0, y, 1.0, y + 5.0]);
    }
    PropertyHelp::set_property_value_uint32_array(&*h, 0x0b57_9c28, &[1, 2, 3, 4, 5]);
    PropertyHelp::set_property_value_float32_array(&*h, 0x0b57_9c29, &[0.25, 0.5, 0.75, 1.0, 1.25]);
    PropertyHelp::set_property_value_uint32(&*h, 0x0b57_9c2a, 42);
    PropertyHelp::set_property_value_float32(&*h, 0x0b57_9c2b, 0.25);

    assert!(l.apply_tunables(&*h));
    assert!(!l.load_occupants_enabled);
    for i in 0..6 {
        let expected_y = 10.0 * (i + 1).to_f32_lossy();
        assert_eq!(curve_output(&l.curves[i], 0.0), expected_y, "curve {i} at x=0");
        assert_eq!(curve_output(&l.curves[i], 1.0), expected_y + 5.0, "curve {i} at x=1");
    }
    // Curve 6 is not read from the exemplar and keeps its default value (1.0).
    assert_eq!(curve_output(&l.curves[6], 0.0), 1.0);
    assert_eq!(l.expand_min_cells, vec![1, 2, 3, 4, 5]);
    assert_eq!(l.expand_memory_factors, vec![0.25, 0.5, 0.75, 1.0, 1.25]);
    assert_eq!(l.max_loaded_cells, 42);
    assert_eq!(l.resume_progress_threshold, 0.25);

    // A negative `0x0b579c2b` value clamps f274 to 0.0.
    PropertyHelp::set_property_value_float32(&*h, 0x0b57_9c2b, -0.5);
    assert!(l.apply_tunables(&*h));
    assert_eq!(l.resume_progress_threshold, 0.0);
}
