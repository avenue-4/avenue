use super::*;

// The fixture no longer holds the region's reference count (`refs`, AddRef x2, Release): the original's
// count was recorded there and nothing reads it; the `Rc` is the count (docs/ARCHITECTURE.md "COM in the
// port"). The cities' counts the port keeps (last Release runs Shutdown) are asserted below.

/// Covers the cell map: the hash function (`RegionalCellHashFunction`), `InsertCity` (x outer loop, y inner loop, one shared autoref), `GetCity`, `IsCitySpaceOccupied`, `RemoveCity` (cells erased, city shut down, the autoref released along with the held reference), and `GetAllCities` (one entry per city).
#[test]
fn r7_o0_05_cells() {
    assert_eq!(RegionalCellHashFunction::hash(&GridPoint { x: 0x13, y: 0x25 }), 0x35);
    assert_eq!(RegionalCellHashFunction::hash(&GridPoint { x: -1, y: -2 }), 0xfe);
    let r = RegionImpl::new();
    let mk = |x: i32, y: i32, w: i32, h: i32| {
        let c = RegionalCity::new();
        {
            let mut d = c.data.borrow_mut();
            d.tile_x = x;
            d.tile_y = y;
            d.size_x = w;
            d.size_y = h;
        }
        c
    };
    let cities: Vec<Rc<dyn RegionalCityInterface>> = vec![mk(0, 0, 1, 1), mk(1, 0, 2, 2), mk(4, 4, 4, 4)];
    for c in &cities {
        assert!(!r.is_city_space_occupied(&**c));
        r.insert_city(Some(c));
        assert!(r.is_city_space_occupied(&**c));
    }
    assert_eq!(r.cells.borrow().len(), 1 + 4 + 16);
    assert!(Rc::ptr_eq(&r.get_city(2, 1).unwrap(), &cities[1]));
    assert!(Rc::ptr_eq(&r.get_city(7, 7).unwrap(), &cities[2]));
    assert!(r.get_city(3, 3).is_none());
    let a = r.get_city_ref(4, 4).unwrap();
    assert!(Rc::ptr_eq(&a, &r.get_city_ref(7, 5).unwrap()), "one autoref per city");
    let mut all = Vec::new();
    r.get_all_cities(&mut all);
    assert_eq!(all.len(), 3);
    assert_eq!(framework::refcount::get(&*cities[2]), 2, "InsertCity's autoref + GetAllCities' list");
    r.get_all_cities(&mut all);
    assert_eq!(framework::refcount::get(&*cities[2]), 2, "the list's clear releases");
    let mut c2 = Some(cities[2].clone());
    r.remove_city(&mut c2);
    assert!(c2.is_none());
    assert!(a.borrow().is_none(), "the autoref is deleted");
    assert_eq!(framework::refcount::get(&*cities[2]), 1);
    assert_eq!(r.cells.borrow().len(), 5);
    assert!(r.get_city(7, 7).is_none());
}
