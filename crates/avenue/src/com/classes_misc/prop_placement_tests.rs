use super::*;
use ::av_lib::prop_occupant::{PropPlacementPropertiesFactory, TYPE_ID_PROP_PLACEMENT_PROPERTIES};
use persist::iface::{IID_IGZ_PERSIST_RESOURCE, IID_IGZ_PERSIST_RESOURCE_FACTORY};

use ::av_networks::fakes::FakePersistDBSerialRecord;

fn factory() -> Rc<dyn PersistResourceFactory> {
    let b: Rc<dyn framework::Object> = create_prop_placement_properties_factory().into();
    b.clone().by_id(IID_IGZ_PERSIST_RESOURCE_FACTORY).expect("face").role::<dyn PersistResourceFactory>().expect("Rc")
}

/// The resource `CreateInstance` handed out: the PersistResourceInterface face itself, or (for IID 1)
/// the Object face queried for it, as the original's caller reads the same `this`.
fn res(o: Option<framework::DynObj>) -> Rc<dyn PersistResourceInterface> {
    use framework::object::RoleLookup;
    let face = o.expect("out");
    face.role::<dyn PersistResourceInterface>()
        .or_else(|| face.role::<dyn framework::Object>()?.role::<dyn PersistResourceInterface>())
        .expect("cIGZPersistResource")
}

fn concrete(r: &Rc<dyn PersistResourceInterface>) -> Rc<PropPlacementPropertiesResource> {
    use framework::object::RoleLookup;
    r.role::<PropPlacementPropertiesResource>().expect("cSC4PropPlacementProperties")
}

/// The factory for the prop placement properties type (`0xa83479ea`). It answers the persist-resource factory IIDs `0xa56b8f17` and `1`.
#[test]
fn table_entry_is_the_factory() {
    assert!(crate::com::classes::factory(0xa83479ea).is_some());
    let b: Rc<dyn framework::Object> = create_prop_placement_properties_factory().into();
    assert!(b.clone().by_id(IID_IGZ_PERSIST_RESOURCE_FACTORY).is_some());
    assert!(b.clone().by_id(1).is_some());
    assert!(b.clone().by_id(IID_IGZ_PERSIST_RESOURCE).is_none());
}

/// Any other type ID returns false and leaves `out` null.
#[test]
fn create_instance_rejects_other_types() {
    let f = factory();
    let mut out = None;
    assert!(!f.create_instance(TYPE_ID_PROP_PLACEMENT_PROPERTIES ^ 1, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    assert!(out.is_none());
    assert!(!f.create_instance(0, 1, &mut out, 0, None));
    assert!(out.is_none());
}

/// For type `0xa83479d3` with an IID the resource answers, returns the new resource with empty vectors (`k_zero`) and a reference count of 1, taken from the query's `AddRef`.
/// For an IID it does not answer, deletes the resource and returns false.
#[test]
fn create_instance_builds_and_queries() {
    let f = factory();
    for iid in [IID_IGZ_PERSIST_RESOURCE, 1] {
        let mut out = None;
        assert!(f.create_instance(TYPE_ID_PROP_PLACEMENT_PROPERTIES, iid, &mut out, 0, None));
        let r = res(out);
        assert_eq!(r.get_ref_count(), 1);
        let c = concrete(&r);
        assert_eq!(*c.props.borrow(), ::av_lib::prop_occupant::PropPlacementProperties::new());
        assert_eq!(c.props.borrow().vectors, [[0.0f32; 3]; 4]);
    }
    let mut out = None;
    assert!(!f.create_instance(TYPE_ID_PROP_PLACEMENT_PROPERTIES, 0x1234_5678, &mut out, 0, None));
    assert!(out.is_none());
}

/// PersistResource's key slots on the resource.
#[test]
fn resource_key_slots() {
    let r = PropPlacementPropertiesResource::new();
    r.set_type(TYPE_ID_PROP_PLACEMENT_PROPERTIES);
    r.set_group(7);
    r.set_instance(9);
    assert_eq!((r.get_type(), r.get_group(), r.get_instance()), (TYPE_ID_PROP_PLACEMENT_PROPERTIES, 7, 9));
    r.set_key(&persist::iface::PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 });
    let k = r.get_key();
    assert_eq!((k.type_id, k.group_id, k.instance_id), (1, 2, 3));
    assert!(r.clone().by_id(IID_IGZ_PERSIST_RESOURCE).is_some());
    assert!(r.clone().by_id(0x1234).is_none());
}

/// Reads the fields in order: six uint8 values, sixteen float32 values, then an 80-byte void field,
/// into the record's fields.
/// Returns true even if the record fails a field.
#[test]
fn serial_read_reads_the_fields_in_order() {
    let rec = FakePersistDBSerialRecord::new("rec");
    let n8 = Rc::new(std::cell::Cell::new(0u64));
    let nf = Rc::new(std::cell::Cell::new(0u32));
    let a = n8.clone();
    rec.on("GetFieldUint8", move |c| {
        a.set(a.get() + 1);
        c.out(0, 0x10 + a.get());
    });
    let b = nf.clone();
    rec.on("GetFieldFloat32", move |c| {
        b.set(b.get() + 1);
        c.out(0, u64::from((b.get().to_f32_lossy() * 0.5).to_bits()));
    });
    let r = PropPlacementPropertiesResource::new();
    let _ = ::av_networks::fakes::log_take();
    assert!(ResourceFactoryChild::serial_read(
        &PropPlacementPropertiesFactory,
        &(r.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    let log = ::av_networks::fakes::log_take();
    let calls: Vec<&str> = log.lines().map(|l| l.split('(').next().unwrap()).collect();
    let mut want = vec!["rec.GetFieldUint8"; 6];
    want.extend(vec!["rec.GetFieldFloat32"; 16]);
    want.push("rec.pure27");
    assert_eq!(calls, want);
    assert!(log.lines().last().unwrap().ends_with(",0x50)"), "{log}");
    let p = r.props.borrow();
    assert_eq!((p.byte_1c, p.byte_1d, p.bytes_1e), (0x11, 0x12, [0x13, 0x14, 0x15, 0x16]));
    assert_eq!(p.vectors[0], [0.5, 1.0, 1.5]);
    assert_eq!(p.vectors[3], [5.0, 5.5, 6.0]);
    assert_eq!(p.floats_54, [6.5, 7.0, 7.5, 8.0]);
}

/// Writes the resource's values back in the same order: six uint8 via `SetFieldUint8`, sixteen float32 via `SetFieldFloat32`, then the void field via `SetFieldVoid`.
/// Returns true.
#[test]
fn serial_write_writes_the_fields_in_order() {
    let rec = FakePersistDBSerialRecord::new("w");
    let r = PropPlacementPropertiesResource::new();
    {
        let mut p = r.props.borrow_mut();
        p.byte_1c = 1;
        p.byte_1d = 2;
        p.bytes_1e = [3, 4, 5, 6];
        p.vectors = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0], [10.0, 11.0, 12.0]];
        p.floats_54 = [13.0, 14.0, 15.0, 16.0];
    }
    let _ = ::av_networks::fakes::log_take();
    assert!(ResourceFactoryChild::serial_write(
        &PropPlacementPropertiesFactory,
        &(r.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    let log = ::av_networks::fakes::log_take();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 23, "{log}");
    assert_eq!(
        &lines[..6],
        &[
            "w.SetFieldUint8(0x1)",
            "w.SetFieldUint8(0x2)",
            "w.SetFieldUint8(0x3)",
            "w.SetFieldUint8(0x4)",
            "w.SetFieldUint8(0x5)",
            "w.SetFieldUint8(0x6)"
        ]
    );
    for (i, l) in lines[6..22].iter().enumerate() {
        assert_eq!(*l, format!("w.SetFieldFloat32({})", i + 1));
    }
    assert!(lines[22].starts_with("w.pure51("), "{log}");
}

/// A resource that is not a PropPlacementProperties (the port's divergence): false, no
/// record call.
#[test]
fn serial_on_a_foreign_resource_is_false() {
    let rec = FakePersistDBSerialRecord::new("x");
    let other = KeyAcceleratorResource::new();
    let _ = ::av_networks::fakes::log_take();
    assert!(!ResourceFactoryChild::serial_read(
        &PropPlacementPropertiesFactory,
        &(other.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    assert!(!ResourceFactoryChild::serial_write(
        &PropPlacementPropertiesFactory,
        &(other.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rec.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    assert_eq!(::av_networks::fakes::log_take(), "");
}
