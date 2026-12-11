//! Exemplar patching at the exemplar factory: an exemplar read from a record through the factory's
//! `CreateInstance(record)`, as the resource manager reads one, gets the installed patches for its key when exemplar
//! patching is on. The records are hand-built binary exemplars and cohorts; no plugin data is used.
use super::*;
use av_iface::{ResExemplarCohortInterface, ResExemplarInterface};
use av_res::exemplar_patches::{self, ExemplarPatches, PATCH_GROUP, PATCH_TARGETS};
use persist::iface::{IID_IGZ_PERSIST_RESOURCE, PersistResourceKey};

const TARGET: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x0b58_4001, instance_id: 0x0000_0001 };
const PATCH: PersistResourceKey = PersistResourceKey { type_id: 0x0534_2861, group_id: PATCH_GROUP, instance_id: 2 };
/// A property the exemplar has (1) and the patch sets (99).
const P_SHARED: u32 = 0x4a00_0010;

/// One binary property: ID, kind 0 (a variant), the record type (3 uint32, 0x8003 uint32 array), the value(s).
fn prop(id: u32, db_type: u32, values: &[u32]) -> Vec<u8> {
    let mut b = id.to_le_bytes().to_vec();
    b.push(0);
    b.extend_from_slice(&db_type.to_le_bytes());
    if db_type & 0x8000 != 0 {
        b.extend_from_slice(&u32::try_from(values.len()).unwrap().to_le_bytes());
    }
    for v in values {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

/// A binary record: the header, a zero parent key, the count, the properties.
fn record(key: PersistResourceKey, header: [u8; 8], props: &[Vec<u8>]) -> Rc<dyn PersistDBRecord> {
    let mut b = header.to_vec();
    for v in [0u32, 0, 0, u32::try_from(props.len()).unwrap()] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for p in props {
        b.extend_from_slice(p);
    }
    crate::db_segment::ReadRecord::detached(key, b, false)
}

/// The patch index with one patch cohort, read through the cohort factory, setting `P_SHARED` = 99 on `TARGET`.
fn one_patch() -> ExemplarPatches {
    let f = PersistFactory::new(std::cell::RefCell::new(::av_res::res_exemplar::ResExemplarCohortFactory::new()));
    let rec = record(
        PATCH,
        *b"CQZB1###",
        &[prop(PATCH_TARGETS, 0x8003, &[TARGET.group_id, TARGET.instance_id]), prop(P_SHARED, 3, &[99])],
    );
    let mut out = None;
    assert!(f.create_instance_from_record(&rec, IID_IGZ_PERSIST_RESOURCE, &mut out, 0, None));
    let cohort = out
        .and_then(|o| o.role::<dyn PersistResourceInterface>())
        .and_then(|r| r.role::<dyn ResExemplarCohortInterface>());
    let holder = cohort.expect("the cohort").as_isc_property_holder().expect("its property holder");
    let mut patches = ExemplarPatches::default();
    assert_eq!(patches.add_patch(&holder), Ok(1));
    patches
}

/// `TARGET` read through the exemplar factory for `iid`; its `P_SHARED` (1 in the record).
fn read_target(iid: u32) -> Option<u32> {
    let f = PersistFactory::new(std::cell::RefCell::new(
        ::av_res::res_lib_com_director::ResourceLibCOMDirector::create_sc_res_exemplar_factory(),
    ));
    let rec = record(TARGET, *b"EQZB1###", &[prop(P_SHARED, 3, &[1])]);
    let mut out = None;
    assert!(f.create_instance_from_record(&rec, iid, &mut out, 0, None));
    let ex = out.and_then(|o| o.role::<dyn ResExemplarInterface>()).expect("the exemplar");
    let mut v = 0;
    ex.as_isc_property_holder()?.get_property_u32(P_SHARED, &mut v).then_some(v)
}

/// Behaviour: with exemplar patching off, the exemplar factory's record read gives the record's values even with a
/// patch index installed.
/// Why: the original's `cSCResExemplarFactory` read (`CreateInstance` from a record, then `SerialRead`) reads the
/// record only; patching is the Resource Loading Hooks DLL's, which Avenue runs only when a mod turns it on.
#[test]
fn off_the_factory_read_is_the_original() {
    exemplar_patches::install(one_patch());
    let v = read_target(IID_IGZ_PERSIST_RESOURCE);
    exemplar_patches::uninstall();
    assert_eq!(v, Some(1));
}
