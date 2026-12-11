use super::*;
use av_iface::{IID_DEMAND, PersistResourceKey};

/// `AddRef` and Release, on the path where the reference count is 2 or more.
#[test]
fn add_ref_and_release_count() {
    let d = Rc::new(Demand::new());
    assert!(!framework::refcount::lookup(&d, 0x1234));
    assert!(framework::refcount::lookup(&d, IID_DEMAND)); // a hit adds a reference, as the original's lookup
    // Demand is a counted class (COUNTED_CLASSES): the count is behaviour.
    assert_eq!(framework::refcount::add_ref(&*d), 2);
    assert_eq!(framework::refcount::release(&*d), 1);
}

/// The constructor sets the active-demand maximum to about +8.5e37 and the minimum to about -8.5e37.
/// `SetActiveDemandMax` never lets the maximum drop below the minimum, and `SetActiveDemandMin` never lets the minimum rise above the maximum.
#[test]
fn active_demand_limits_clamp_each_other() {
    let d = Demand::new();
    assert_eq!(
        (d.query_active_demand_max(), d.query_active_demand_min()),
        (f32::from_bits(F34_INIT_BITS), f32::from_bits(F38_INIT_BITS))
    );
    d.set_active_demand_max(100.0);
    d.set_active_demand_min(-50.0);
    assert_eq!((d.query_active_demand_max(), d.query_active_demand_min()), (100.0, -50.0));
    d.set_active_demand_max(-80.0);
    assert_eq!(d.query_active_demand_max(), -50.0);
    d.set_active_demand_min(10.0);
    assert_eq!(d.query_active_demand_min(), -50.0);
}

/// `EndOfCycle` moves the cycle's accumulators into supply and demand and then zeroes them. It returns whether either accumulator was non-zero.
/// `CalculateActiveDemand` posts on the real message bus.
#[test]
fn end_of_cycle_moves_the_accumulators() {
    let d = Demand::new();
    *d.message_server.borrow_mut() = Some(framework::message2::MessageServer2::new());
    d.set_supply_value(1.0);
    d.add_to_supply_value(2.0);
    d.add_to_demand_value(5.0);
    d.add_to_demand_value(0.5);
    assert!(d.end_of_cycle());
    assert_eq!((d.query_supply_value(), d.query_demand_value()), (3.0, 5.5));
    assert_eq!((d.query_new_supply(), d.query_new_demand()), (0.0, 0.0));
    assert!(!d.end_of_cycle());
}

fn le(v: &mut Vec<u8>, words: &[u32]) {
    for w in words {
        v.extend_from_slice(&w.to_le_bytes());
    }
}

/// Read: version 1 stores the cap as a percentage byte, converted with `byte * 0.01`. The minimum is read before the maximum. A version above 2 fails, after a status field has been set.
#[test]
fn read_version_1_and_rejects_newer() {
    let mut b = 1u16.to_le_bytes().to_vec();
    le(&mut b, &[7]);
    let floats = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, -20.0, 30.0, 0.25];
    le(&mut b, &floats.map(f32::to_bits));
    b.push(0);
    le(&mut b, &[0.5f32.to_bits(), 0.75f32.to_bits()]);
    b.push(50);
    let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    let d = Demand::new();
    assert!(DemandInterface::read(&d, &*av_testkit::dat::BytesRecord::new(key, b)));
    assert_eq!(d.get_id(), 7);
    assert_eq!((d.query_supply_value(), d.query_demand_value()), (1.0, 2.0));
    assert_eq!((d.query_active_demand_min(), d.query_active_demand_max()), (-20.0, 30.0));
    assert_eq!(d.query_active_demand_value(), 0.25);
    assert_eq!((d.get_economy_modifier(), d.get_tax_modifier()), (0.5, 0.75));
    assert_eq!(d.get_demand_cap().0, 50.0f32 * 0.01);

    let d = Demand::new();
    assert!(!DemandInterface::read(&d, &*av_testkit::dat::BytesRecord::new(key, 3u16.to_le_bytes().to_vec())));
    assert_eq!(d.values_loaded.get(), 1);
}
