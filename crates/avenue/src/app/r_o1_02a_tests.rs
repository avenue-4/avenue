use super::*;

/// Builds the 9-character short `std::string` from three little-endian words (size byte 18), then appends ".sc4".
#[test]
fn do_load_city_ui_literal_from_decomp() {
    let mut b = Vec::new();
    b.extend_from_slice(&1702256979u32.to_le_bytes());
    b.extend_from_slice(&1953055588u32.to_le_bytes());
    b.push(121);
    assert_eq!(18 / 2, b.len());
    assert_eq!(format!("{}.sc4", String::from_utf8(b).unwrap()), "SavedCity.sc4");
}

/// Finds the first ".so" in the lowercased name, which must sit three bytes from the end. The original, non-lowercased name is kept.
#[test]
fn dynamic_library_suffix_rule() {
    assert_eq!(29486u16.to_le_bytes(), *b".s");
    assert_eq!(dynamic_library_file_name("Foo.SO"), "Foo.SO");
    assert_eq!(dynamic_library_file_name("foo"), "foo.so");
    assert_eq!(dynamic_library_file_name("a.so.so"), "a.so.so.so");
    assert_eq!(dynamic_library_file_name("so"), "so.so");
    assert_eq!(dynamic_library_file_name(".so"), ".so");
}

/// Recognises the `[Admin] Enabled` marker. `false` (not case-sensitive) or a single `0` byte disables it.
#[test]
fn dynamic_library_ini_rule() {
    assert_eq!(&1768776769u32.to_le_bytes(), b"Admi");
    assert_eq!(&1650552389u32.to_le_bytes(), b"Enab");
    assert_eq!(&1936482662u32.to_le_bytes(), b"fals");
    let dir = std::env::temp_dir().join(format!("r_o1_02a_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join("plug.so");
    std::fs::write(&lib, b"x").unwrap();
    let lib = lib.to_string_lossy().into_owned();
    assert!(dynamic_library_enabled(&lib), "no ini: enabled");
    for (v, en) in [("FALSE", false), ("0", false), ("00", true), ("true", true), ("no", true)] {
        std::fs::write(dir.join("plug.ini"), format!("[Admin]\nEnabled={v}\n")).unwrap();
        assert_eq!(dynamic_library_enabled(&lib), en, "Enabled={v}");
    }
    std::fs::write(dir.join("plug.ini"), "[Other]\nEnabled=0\n").unwrap();
    assert!(dynamic_library_enabled(&lib), "no entry: enabled");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The city pointer at offset 0x98 is the caller's autoref, the region cell's own reference. `LaunchCity` passes the pointer returned by `GetCity`. Read stores the save's regional city through it, after shutting down the previous one.
/// The region's cells therefore see the same object as `GetRegionalCity`. Neighbour lookups find it, and `ResetRegionalDemands` skips it by pointer.
/// This fixes a bug where a copy was kept. The region then held the region-file city, and Kensington counted itself as a neighbour (supply 9065 and 17384, where the reference gave 0 and 8319 in `scenarios/diff/kensington_paused.lua`).
#[test]
fn read_stores_regional_city_through_the_region_cell_autoref() {
    use crate::region::regional_city::RegionalCity;
    use av_iface::{NationInterface, RegionInterface};
    let mk = |x: i32, y: i32| -> Rc<dyn RegionalCityInterface> {
        let c = RegionalCity::new();
        {
            let mut d = c.data.borrow_mut();
            d.tile_x = x;
            d.tile_y = y;
            d.size_x = 2;
            d.size_y = 2;
        }
        c
    };
    let app = Application::new("t");
    let nation = crate::region::nation::NationImpl::new();
    let region = crate::region::region::RegionImpl::new();
    let (own, neighbour) = (mk(2, 6), mk(2, 8));
    region.insert_city(Some(&own));
    region.insert_city(Some(&neighbour));
    nation.regions.borrow_mut().push(Some(region.clone() as Rc<dyn RegionInterface>));
    nation.active_region_index.set(0);
    *app.nation.borrow_mut() = Some(nation.clone());
    assert!(nation.get_active_region().is_some());

    // LaunchCity hands over the city GetCity gave: the autoref field of that cell is the one
    // checked here.
    app.set_regional_city_iface(region.get_city(3, 7));
    let slot = app.regional_city_slot().expect("+0x98");
    assert!(Rc::ptr_eq(&slot, &region.get_city_ref(2, 6).unwrap()));

    let read = mk(2, 6);
    app.store_read_regional_city(Some(read.clone()));
    let got = app.get_regional_city().expect("GetRegionalCity");
    assert!(Rc::ptr_eq(&got, &read));
    for (x, y) in [(2, 6), (3, 6), (2, 7), (3, 7)] {
        assert!(Rc::ptr_eq(&region.get_city(x, y).unwrap(), &read), "cell {x},{y}");
    }
    assert!(Rc::ptr_eq(&region.get_city(2, 8).unwrap(), &neighbour));
    let mut all = Vec::new();
    region.get_all_cities(&mut all);
    assert_eq!(all.len(), 2, "the region-file city is gone, not a third city");
    assert!(all.iter().any(|c| Rc::ptr_eq(c, &read)) && !all.iter().any(|c| Rc::ptr_eq(c, &own)));

    // A city outside the region keeps an autoref of its own; the region is untouched.
    let outside = mk(9, 9);
    app.set_regional_city_iface(Some(outside));
    app.store_read_regional_city(Some(mk(9, 9)));
    assert!(Rc::ptr_eq(&region.get_city(2, 6).unwrap(), &read));
    assert!(region.get_city(9, 9).is_none());
}

/// The neighbour check uses unsigned 32-bit arithmetic. Touching edges and corners count as neighbours, a one-tile gap does not, and a negative difference wraps to a huge value, so it is skipped.
#[test]
fn close_city_neighbour_test_from_disassembly() {
    // City at x=4, width 4: [4, 8). Neighbours of width 2.
    assert!(city_rect_touches(4, 4, 8, 2)); // right edge: 2+8-4=6 <= 6
    assert!(!city_rect_touches(4, 4, 9, 2)); // one tile gap: 7 > 6
    assert!(city_rect_touches(4, 4, 2, 2)); // left edge: 2+2-4=0 <= 6
    assert!(!city_rect_touches(4, 4, 1, 2)); // 2+1-4 wraps to 0xffffffff
    assert!(city_rect_touches(4, 4, 4, 4)); // the city itself
    assert_eq!(get_path_name_with_ext("/a/b/City - Foo.sc4"), "City - Foo.sc4");
}

/// Behaviour (B0643 follow-up): after the app closes its city, the global city slot is empty, a
/// reader of the slot sees no city, and the closed city is freed.
/// Why: the original's city destructor runs the city-destroyed hook, which nulls the global city
/// pointer when it still points at that city; the app's release at close frees the city, so
/// nothing reads a closed city through the slot afterwards. Before the fix the slot kept its own
/// reference until the next city was created, so the simulator made one extra step on the closed city.
#[test]
fn closing_the_city_empties_the_city_slot() {
    use av_iface::prelude::{Ctx, ctx, enter};
    let _ctx = enter(Rc::new(Ctx::new()));
    let app = Application::new("t");
    let city = City::new_with(1, 0, 0);
    let alive = Rc::downgrade(&city);
    *app.city.borrow_mut() = Some(city.clone() as Rc<dyn CityInterface>);
    drop(city);
    assert!(ctx().try_city().is_some(), "creating the city fills the slot");

    assert!(app.partial_close_city());

    assert!(app.city_iface().is_none());
    assert!(ctx().try_city().is_none(), "the slot still holds the closed city");
    assert!(alive.upgrade().is_none(), "the closed city is still alive");
}

/// Behaviour: the app holds a counted reference on its city, so the simulators' releases during
/// shutdown (power and plumbing each hold one) never hit the last release, which would re-enter
/// the city's shutdown while the simulators are still subscribed to messages.
/// Why: the original app's release is what frees the city; without it the plumbing release was the
/// last one and shut the city down a second time (`SL::spBudgetSim is null` on leaving a city).
#[test]
fn app_holds_a_counted_reference_on_its_city() {
    use av_iface::prelude::{Ctx, enter};
    use framework::refcount;
    let _ctx = enter(Rc::new(Ctx::new()));
    let app = Application::new("t");
    let city = City::new_with(1, 0, 0);
    let alive = Rc::downgrade(&city);
    let face: Rc<dyn CityInterface> = city.clone();
    app.store_city(Some(face.clone()));
    assert_eq!(refcount::get(&*face), 1, "the app's own reference");
    refcount::add_ref(&*face); // power simulator
    refcount::add_ref(&*face); // plumbing simulator
    assert_eq!(refcount::release(&*face), 2, "power release is not the last");
    assert_eq!(refcount::release(&*face), 1, "plumbing release is not the last");
    drop((face, city));
    assert!(app.partial_close_city());
    assert!(alive.upgrade().is_none(), "the app's release frees the city");
}

/// Behaviour: the city-destroyed hook leaves the slot alone when it already holds a newer city.
/// Why: the original compares the slot with the destroyed city's pointer, so a city released after
/// the next one was created does not clear the new city's slot.
#[test]
fn releasing_an_older_city_keeps_the_newer_city_in_the_slot() {
    use av_iface::prelude::{Ctx, ctx, enter};
    let _ctx = enter(Rc::new(Ctx::new()));
    let app = Application::new("t");
    let old = City::new_with(1, 0, 0);
    *app.city.borrow_mut() = Some(old as Rc<dyn CityInterface>);
    let new = City::new_with(2, 0, 0);
    app.release_city();
    let slot = ctx().try_city().expect("the newer city stays in the slot");
    assert!(Rc::ptr_eq(&slot, &(new as Rc<dyn CityInterface>)));
}

/// Returns both the installed language and country IDs as 0, with the flag false.
#[test]
fn installed_language_ids() {
    let (mut l, mut c) = (7, 9);
    assert!(!get_installed_language_and_country_ids(&mut l, &mut c));
    assert_eq!((l, c), (0, 0));
}
