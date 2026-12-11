//! Concrete `DrawContext` type used by av_iface. Its members are checked by the `r_o0_01_draw_context` test in av_scene3d.
use super::*;

/// Default construction leaves the context uninitialized, with shade 1.0, fog distances set to `FLT_MAX`, one stage, the field at offset `0x154` set to 1, and no camera control.
#[test]
fn ctor_defaults() {
    let c = DrawContext::new();
    assert!(!c.initialized.get());
    assert_eq!(c.shade.get(), [1.0; 3]);
    assert_eq!(c.fog_start.get(), f32::MAX);
    assert_eq!(c.fog_end.get(), f32::MAX);
    assert_eq!(c.num_stages.get(), 1);
    assert_eq!(c.byte_154.get(), 1);
    assert_eq!(c.depth_offset.get(), 0);
    assert!(c.camera_control.borrow().is_none());
    assert!(c.driver.borrow().is_none());
}

#[test]
fn set_bits_keeps_the_mask() {
    let c = DrawContext::default();
    c.state.set(PackedRenderStateBits { state: 1, mask: 0xffff_0000 });
    c.set_bits(0x1234);
    assert_eq!(c.bits(), 0x1234);
    assert_eq!(c.state.get().mask, 0xffff_0000);
}

/// `RenderMesh` with no vertices draws nothing. The driver, which is null here, is never reached.
#[test]
fn render_mesh_without_vertices_draws_nothing() {
    let c = DrawContext::new();
    c.render_mesh(&super::super::model_data::ModelMesh::default());
}

/// A camera looking at a city from an oblique angle, as the game's zoomed-in views do.
fn oblique_camera() -> Rc<RefCell<super::super::scene_camera::Camera>> {
    let mut cam = super::super::scene_camera::Camera::new();
    cam.set_position([1234.5, 678.25, -910.75]);
    cam.look_at([512.0, 40.0, 512.0], [0.0, 1.0, 0.0]);
    Rc::new(RefCell::new(cam))
}

/// The model-view matrix the context builds from the camera's view transform.
fn view_matrix(c: &DrawContext) -> [f32; 16] {
    c.assign_view_xform();
    c.model_view_from_1e4()
}

/// Applies a column-major 4x4 matrix to a point.
fn apply(m: &[f32; 16], p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| m[i] * p[0] + m[4 + i] * p[1] + m[8 + i] * p[2] + m[12 + i])
}

/// Without a world origin the context builds exactly the original's model-view matrix, and setting
/// an origin then clearing it restores those exact bits. The active city never sets an origin, so
/// its draws stay bit-exact.
#[test]
fn world_origin_none_is_bit_exact() {
    let vanilla = DrawContext::new();
    *vanilla.camera.borrow_mut() = Some(oblique_camera());
    let expected = view_matrix(&vanilla);
    let expected_flags = vanilla.xform_1e4.borrow().flags;

    let c = DrawContext::new();
    *c.camera.borrow_mut() = Some(oblique_camera());
    assert_eq!(c.world_origin(), None);
    c.set_world_origin(Some([1024.0, 0.0, -2048.0]));
    let _ = view_matrix(&c);
    c.set_world_origin(None);
    let restored = view_matrix(&c);

    assert_eq!(restored.map(f32::to_bits), expected.map(f32::to_bits));
    assert_eq!(c.xform_1e4.borrow().flags, expected_flags);
}

/// With a world origin `o`, the matrix maps a point given in the tile's local metres to where the
/// vanilla matrix maps that point moved by `o`: the scene is drawn `o` metres away, in one place for
/// terrain, models and overlays. Changing the origin marks the transform for a reload, and a model
/// transform multiplied in afterwards keeps the origin.
#[test]
fn world_origin_translates_model_view() {
    let vanilla = DrawContext::new();
    *vanilla.camera.borrow_mut() = Some(oblique_camera());
    let base = view_matrix(&vanilla);

    let c = DrawContext::new();
    *c.camera.borrow_mut() = Some(oblique_camera());
    c.xform_dirty.set(1);
    let origin = [-1024.0, 0.0, 3072.0];
    c.set_world_origin(Some(origin));
    assert_eq!(c.world_origin(), Some(origin));
    assert_eq!(c.xform_dirty.get(), 0, "a new origin must force a model-view reload");
    let shifted = view_matrix(&c);

    for p in [[0.0, 0.0, 0.0], [10.0, 25.0, 100.0], [1023.0, -5.0, 1023.0], [-300.0, 400.0, 7.5]] {
        let moved = [p[0] + origin[0], p[1] + origin[1], p[2] + origin[2]];
        let got = apply(&shifted, p);
        let want = apply(&base, moved);
        for k in 0..3 {
            assert!((got[k] - want[k]).abs() < 1e-2, "point {p:?} axis {k}: {} vs {}", got[k], want[k]);
        }
    }
    // The rotation part is untouched: only the translation column moves.
    assert_eq!(
        shifted[..12].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        base[..12].iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    assert_ne!(shifted[12..15], base[12..15]);

    // A model transform multiplied into the view keeps the origin (the translation flag is set).
    let model = Transform {
        flags: 1,
        rot: Matrix3 { rows: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)] },
        trans_scale: [5.0, 0.0, 6.0, 1.0],
        ..Transform::default()
    };
    c.xform_1e4.borrow_mut().mul_assign(&model);
    let with_model = c.model_view_from_1e4();
    let got = apply(&with_model, [0.0, 0.0, 0.0]);
    let want = apply(&base, [5.0 + origin[0], origin[1], 6.0 + origin[2]]);
    for k in 0..3 {
        assert!((got[k] - want[k]).abs() < 1e-2, "model origin axis {k}: {} vs {}", got[k], want[k]);
    }

    // Setting the same origin again changes nothing.
    c.xform_dirty.set(1);
    c.set_world_origin(Some(origin));
    assert_eq!(c.xform_dirty.get(), 1);
}
