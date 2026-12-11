use super::*;

/// Covers the default values the constructor stores and the counter increment performed by `MakeIdentity`.
#[test]
fn new_sets_constructor_defaults() {
    let c = Camera::new();
    assert_eq!(c.ref_count, 0);
    assert_eq!(c.viewport, [100.0, 100.0]);
    assert_eq!(c.depth_size, 65536.0);
    assert_eq!(c.subview, [0.0, 0.0, 100.0, 100.0]);
    assert_eq!(c.subview_on, 0);
    assert_eq!(c.projection_state, 1);
    assert_eq!(c.projection_type, 0);
    assert_eq!((c.near, c.far, c.left, c.right, c.v198, c.v19c), (1.0, 2.0, -1.0, 1.0, 1.0, -1.0));
    // Flags are 0 after the identity literal, so MakeIdentity leaves the counters at 0.
    assert_eq!(c.local.counter, 0);
    assert_eq!(c.local.rot, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(Camera::default(), c);
}

/// Covers reference counting through `AddRef` and `Release`, and the interface lookup.
#[test]
fn ref_count_and_query_interface() {
    let mut c = Camera::new();
    assert_eq!(c.add_ref(), 1);
    assert_eq!(c.add_ref(), 2);
    assert_eq!(c.release(), 1);
    // Below 2 the original deletes the object and returns 0; the count stays.
    assert_eq!(c.release(), 0);
    assert_eq!(c.ref_count, 1);
    assert!(c.query_interface(IID_S3D_CAMERA));
    assert!(c.query_interface(1));
    assert!(!c.query_interface(0x1234));
    assert_eq!(c.ref_count, 3);
    assert!(c.init());
    assert!(c.shutdown());
}

/// Covers `SetViewport`, `SetSubview`, `ClearSubview` and `SetDepthSize`: the values each stores and the projection-state updates they trigger.
#[test]
fn viewport_and_subview_bump_projection_state() {
    let mut c = Camera::new();
    c.set_viewport(640.0, 480.0);
    assert_eq!(c.subview, [0.0, 0.0, 640.0, 480.0]);
    assert_eq!(c.projection_state, 3);
    c.set_subview(1.0, 2.0, 3.0, 4.0);
    assert_eq!(c.subview_on, 1);
    assert_eq!(c.subview, [1.0, 2.0, 3.0, 4.0]);
    c.clear_subview();
    assert_eq!(c.subview_on, 0);
    assert_eq!(c.subview, [0.0, 0.0, 640.0, 480.0]);
    c.set_depth_size(10.0);
    assert_eq!(c.depth_size, 10.0);
    assert_eq!(c.projection_state, 6);
}

/// Covers `SetPosition`, `LookAt` and `ViewXform`.
#[test]
fn look_at_builds_axes_and_view_inverts() {
    let mut c = Camera::new();
    c.set_position([0.0, 0.0, 10.0]);
    assert_eq!(c.position(), [0.0, 0.0, 10.0]);
    assert_eq!(c.local.flags & 1, 1);
    assert_eq!(c.view_state(), 1);
    c.look_at([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    assert_eq!(c.view_state(), 3);
    assert_eq!(c.look_stamp, 3);
    // z = (0,0,1), x = up x z = (1,0,0), y = z x x = (0,1,0).
    assert_eq!(c.local.rot, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(c.look_at_target(), [0.0, 0.0, 0.0]);
    let v = *c.view_xform();
    assert_eq!(v.trans, [0.0, 0.0, -10.0]);
    assert_eq!(v.counter, 2);
    assert_eq!(c.view_stamp, 3);
}

/// Covers `SetOrtho` and `GetViewVolume` when a viewport offset is applied.
#[test]
fn ortho_and_view_volume() {
    let mut c = Camera::new();
    assert!(c.set_ortho(-2.0, 2.0, 3.0, -3.0, 0.5, 50.0));
    assert_eq!(c.projection_type(), 1);
    assert_eq!(c.projection_state(), 2);
    assert_eq!(c.view_volume(), [-2.0, 2.0, 3.0, -3.0, 0.5, 50.0]);
    c.set_viewport_offset([10.0, 0.0]);
    // dx = (2 - -2) * 10 / 100.
    assert_eq!(c.view_volume()[0], -2.0 + 0.4);
    c.set_depth_offset(0.25);
    assert_eq!(c.depth_offset, 0.25);
    assert_eq!(c.projection_state(), 4);
}

#[test]
fn to_bytes_lays_out_offsets() {
    let c = Camera::new();
    let b = c.to_bytes();
    assert_eq!(b.len(), 0x1A8);
    let f = |at: usize| f32::from_le_bytes(b[at - 8..at - 4].try_into().unwrap());
    assert_eq!(f(0x0C), 100.0);
    assert_eq!(f(0x14), 65536.0);
    assert_eq!(f(0x18C), 2.0);
    assert_eq!(u32::from_le_bytes(b[0x180 - 8..0x184 - 8].try_into().unwrap()), 1);
}
