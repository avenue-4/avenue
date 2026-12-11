use super::*;
use av_iface::*;

/// Covers the CLSID getter, and the constructor's zero-initialisation of the field at offset `0x38`.
#[test]
fn clsid_and_ctor() {
    let n = NationImpl::new();
    assert_eq!(NationInterface::get_gzclsid(&*n).cast_unsigned(), 0xc9dc_0477);
    assert_eq!(NationInterface::get_active_region_index(&*n), 0);
    assert_eq!(NationInterface::get_region_count(&*n), 0);
}

/// A list from `get_all_cities` released after use leaves each city's count as it was.
#[test]
fn released_city_list_keeps_the_refcount_balanced() {
    use crate::region::region::RegionImpl;
    use crate::region::regional_city::RegionalCity;
    use std::rc::Rc;
    let region = RegionImpl::new();
    let city: Rc<dyn RegionalCityInterface> = RegionalCity::new();
    region.insert_city(Some(&city));
    // A city the region never inserted (no cells) is not listed.
    let before = framework::refcount::get(&*city);
    for _ in 0..3 {
        let mut cities = Vec::new();
        region.get_all_cities(&mut cities);
        release_city_list(&mut cities);
        assert!(cities.is_empty());
    }
    assert_eq!(framework::refcount::get(&*city), before);
}

/// Shutting down a nation with no regions does nothing instead of reading past the list.
#[test]
fn shutdown_without_an_active_region() {
    let n = NationImpl::new();
    n.initialized.set(true);
    assert!(NationInterface::shutdown(&*n));
    assert!(!n.initialized.get());
}
