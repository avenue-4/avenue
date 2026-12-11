//! The resource-manager slots wrapper lists the manager's available keys through a borrowed predicate.
//! The original hands a key filter object to the manager, which asks it about every key of every segment and
//! keeps the accepted ones in segment order; the wrapper must return exactly those keys, in that order.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::PersistResourceKey;
use av_iface::sl::FnResourceManager;
use av_res::exemplar_cache::{PersistResourceManagerSlots, PersistRmSlots};

fn key(type_id: u32, instance_id: u32) -> PersistResourceKey {
    PersistResourceKey { type_id, group_id: 7, instance_id }
}

fn slots() -> PersistRmSlots {
    let keys = vec![key(1, 30), key(2, 10), key(1, 20), key(3, 5)];
    PersistRmSlots(Rc::new(FnResourceManager {
        available_keys: Some(Box::new(move || keys.clone())),
        ..Default::default()
    }))
}

#[test]
fn without_a_filter_every_key_is_listed_in_manager_order() {
    let got = slots().get_available_resource_list(None).expect("list");
    assert_eq!(got, vec![key(1, 30), key(2, 10), key(1, 20), key(3, 5)]);
}

#[test]
fn a_borrowed_predicate_keeps_only_accepted_keys_in_manager_order() {
    // The predicate borrows a local, which a filter object owned by the manager could not hold.
    let wanted = Cell::new(1u32);
    let accept = |k: &PersistResourceKey| k.type_id == wanted.get();
    let got = slots().get_available_resource_list(Some(&accept)).expect("list");
    assert_eq!(got, vec![key(1, 30), key(1, 20)]);
    wanted.set(9);
    assert_eq!(slots().get_available_resource_list(Some(&accept)).expect("list"), Vec::new());
}
