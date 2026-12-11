//! Behaviour tests of the mini map's `DoMessage`: what a placed zone does to the mini map. The message is the typed one the zone manager posts when a zone is placed. The inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{World, original};
use av_ui::win_mini_map::WinMiniMap;

/// Behaviour: a placed zone (message 0x07699455) marks the mini map's terrain and map dirty over the placed region's bounds, passing the region the zone manager posts to `InvalidateTZMapRect`.
/// Why: the first zone a player paints while the mini map is up must redraw it. Reading the region from the wrong slot previously panicked, so the region is read as a rect.
#[test]
fn a_placed_zone_marks_its_region_dirty() {
    let zone = original!("cSC4WinMiniMap::DoMessage", "0x07699455: InvalidateTZMapRect(GetVoid2)");
    let _w = World::builder().bus().build();
    let (_wm, _gs) = av_win::testing::setup(64, 64);
    let mm = WinMiniMap::new();
    assert!(!mm.terrain_dirty() && !mm.map_dirty());
    let region = CellRegion::<i32> { bounds: GridRect { x1: 4, y1: 6, x2: 9, y2: 11 }, ..Default::default() };
    let holder: Rc<dyn CellRegionHolderInterface> = CellRegionHolder::new(region);
    let m = msg::make::<msg::ZoneChange>(&msg::ZoneChange { region: Some(holder), zone_type: 1, ..Default::default() });
    assert!(MessageTarget2Interface::do_message(&*mm, &m), "{zone}");
    assert!(mm.terrain_dirty() && mm.map_dirty(), "{zone}");
}

/// Behaviour: Init subscribes the mini map to its nine messages on `SL::spMS2` (the zone and network changes, and the terrain and city init/shutdown it redraws on), once the window has a graphic system to make its buffer with.
/// Init creates the buffer from the graphic system and sets up the window before subscribing.
/// Why: the mini map needs all nine messages to keep its redraws current.
#[test]
fn init_subscribes_the_nine_messages() {
    let subs = original!("cSC4WinMiniMap::Init", "nine SL::spMS2->AddNotification after cGZWin::Init");
    let city = av_testkit::city::FakeCity::new();
    city.cell_count.set((64, 64));
    let w = World::builder().bus().city(city.rc()).build();
    let (_wm, _gs) = av_win::testing::setup(64, 64);
    let gs = graphic::simgl::graphic_system::GraphicSystemImpl::new();
    graphic::services::register_graphic_system(&gs);
    let mm = WinMiniMap::new();
    // The layout sets the area before Init: the buffer's side comes from SetArea.
    av_win::win::WinInterface::set_area(&*mm, 0, 0, 128, 128);
    assert!(av_win::win::WinInterface::init(&*mm), "{subs}");
    let mut want = av_ui::win_mini_map::NOTIFICATIONS.to_vec();
    want.sort_unstable();
    let got: Vec<u32> = w.subscriptions(&mm).into_iter().filter(|t| want.contains(t)).collect();
    assert_eq!(got, want, "{subs}");
    graphic::services::clear();
}

/// Behaviour: the nine messages Init subscribes to are exactly the set the mini map needs, given as message ids.
/// Why: the mini map's tick, zone, terrain and camera-view messages drive the redraw and the view rectangle; a missing one leaves that part of the map stale.
#[test]
fn notifications_equal_the_originals_nine_messages() {
    let subs = original!("cSC4WinMiniMap::Init", "nine AddNotification ids");
    let mut want: Vec<u32> = vec![
        0x0769_9455,
        0x26d3_1ec1,
        0x26d3_1ec2,
        0x278e_6003,
        0x678e_6e3a,
        0x8917_1496,
        0xa6b7_9602,
        0xa6b7_9612,
        0xc53d_10aa,
    ];
    want.sort_unstable();
    let mut got = av_ui::win_mini_map::NOTIFICATIONS.to_vec();
    got.sort_unstable();
    assert_eq!(got, want, "{subs}");
}

/// Behaviour: once the city is up, the mini map also subscribes to the occupant inserted/removed messages (0x99ef1142 / 0x99ef1143), and only when its occupant-hook flag bit (value 2) is set.
/// Hooking is skipped if it has already been done or the city is not initialised. It runs last during city init.
/// Why: without these subscriptions a placed road would never reach the network layer of the map.
#[test]
fn hooking_occupants_subscribes_the_two_occupant_messages() {
    let hook = original!("cSC4WinMiniMap::HookOccupantMessages", "AddNotification 0x99ef1142/3 when city up");
    let w = World::builder().bus().build();
    let (_wm, _gs) = av_win::testing::setup(64, 64);
    let mm = WinMiniMap::new();
    let occ = [av_ui::win_mini_map::MSG_OCCUPANT_INSERTED, av_ui::win_mini_map::MSG_OCCUPANT_REMOVED];
    assert_eq!(occ, [0x99ef_1142, 0x99ef_1143], "{hook}");
    mm.hook_occupant_messages(); // city not initialised: nothing
    assert!(w.subscriptions(&mm).iter().all(|t| !occ.contains(t)), "{hook}");
    mm.put_city_init(true);
    mm.hook_occupant_messages();
    let got: Vec<u32> = w.subscriptions(&mm).into_iter().filter(|t| occ.contains(t)).collect();
    assert_eq!(got.len(), 2, "{hook}");
}
