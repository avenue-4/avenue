//! The material manager service: its interface lookup, reference count, the creation calls it
//! leaves unimplemented, and its stats string.

use av_scene3d::material::Material;
use av_scene3d::material_manager::{
    IID_IGZ_SYSTEM_SERVICE, IID_IS3D_MATERIAL_MANAGER, MaterialManagerCom, MaterialManagerFace,
};

/// A new manager has no references.
/// Why: the framework takes the first reference when it registers the service.
#[test]
fn a_new_manager_starts_with_no_references() {
    assert_eq!(MaterialManagerCom::new().ref_count(), 0);
}

/// The lookup answers its own interface with the manager, the system-service ID with the service
/// subobject and ID 1 with the base unknown; each answer adds one reference.
/// Why: the framework finds the service by the system-service ID and callers by the manager ID.
#[test]
fn query_interface_answers_three_ids_and_adds_a_reference_each() {
    let m = MaterialManagerCom::new();
    assert_eq!(m.query_interface(IID_IS3D_MATERIAL_MANAGER), Some(MaterialManagerFace::Manager));
    assert_eq!(m.query_interface(IID_IGZ_SYSTEM_SERVICE), Some(MaterialManagerFace::SystemService));
    assert_eq!(m.query_interface(1), Some(MaterialManagerFace::Unknown));
    assert_eq!(m.ref_count(), 3);
}

/// Any other ID is refused and takes no reference.
/// Why: a failed lookup must not leak a reference.
#[test]
fn query_interface_refuses_other_ids_without_a_reference() {
    let m = MaterialManagerCom::new();
    for iid in [0, 2, 0xFAC0_E219, 0xFAC0_E21B, u32::MAX] {
        assert_eq!(m.query_interface(iid), None, "iid {iid:#x}");
    }
    assert_eq!(m.ref_count(), 0);
}

/// The interface IDs are the material manager's and the framework's system service's.
/// Why: these numbers are the lookup keys shared with mods and the framework.
#[test]
fn interface_ids_are_stable() {
    assert_eq!(IID_IS3D_MATERIAL_MANAGER, 0xFAC0_E21A);
    assert_eq!(IID_IGZ_SYSTEM_SERVICE, 0x287F_B697);
}

/// `add_ref` returns the new count; `release` returns the decremented count while two or more
/// references remain, and 0 for the last one, leaving the count at 0.
/// Why: the owner drops the manager when `release` reports 0.
#[test]
fn add_ref_and_release_count_up_and_down_to_zero() {
    let m = MaterialManagerCom::new();
    assert_eq!((m.add_ref(), m.add_ref(), m.add_ref()), (1, 2, 3));
    assert_eq!(m.release(), 2);
    assert_eq!(m.release(), 1);
    assert_eq!(m.release(), 0);
    assert_eq!(m.ref_count(), 0);
}

/// Releasing an unreferenced manager stays at 0 instead of wrapping around.
/// Why: an extra release must not turn into a huge count that keeps the object alive forever.
#[test]
fn release_at_zero_does_not_underflow() {
    let m = MaterialManagerCom::new();
    assert_eq!(m.release(), 0);
    assert_eq!(m.release(), 0);
    assert_eq!(m.ref_count(), 0);
    assert_eq!(m.add_ref(), 1);
}

/// Creating instances by ID or by name, and variants, are not implemented: every call fails.
/// Why: materials are created from the model resources, never through this service.
#[test]
fn the_creation_calls_all_fail() {
    let m = MaterialManagerCom::new();
    assert!(!m.create_material_instance_id(0));
    assert!(!m.create_material_instance_id(0x1234_5678));
    assert!(!m.create_material_instance_name(""));
    assert!(!m.create_material_instance_name("brick"));
    assert!(!m.create_material_variant(&Material::default(), 3));
    assert_eq!(m.ref_count(), 0, "a failed creation takes no reference");
}

/// The stats string replaces whatever the buffer held with "Nothing to report" and returns its
/// length.
/// Why: the debug console prints the stats of every service.
#[test]
fn the_stats_string_is_nothing_to_report() {
    let m = MaterialManagerCom::new();
    let mut out = String::from("previous content that is longer than the stats");
    assert_eq!(m.get_stats_string(&mut out), 17);
    assert_eq!(out, "Nothing to report");
    let mut empty = String::new();
    assert_eq!(m.get_stats_string(&mut empty), 17);
    assert_eq!(empty, "Nothing to report");
}
