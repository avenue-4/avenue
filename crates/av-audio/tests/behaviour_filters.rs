//! Behaviour tests of the ambience filters: the conditions the ambience layers ask before they play a loop (day or night, zoom, view level, sim speed, driving mode, what a cell holds, what an occupant is). Through the test facade only (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_testkit::api::*;
use av_testkit::original;
use framework::cast::*;

// CLSIDs of the audio COM director constructor.
const IS_DAY: u32 = 0xca42_6982;
const IS_NIGHT: u32 = 0x8a40_1e0f;
const IS_ZOOM: [u32; 5] = [0x6a42_6995, 0x0a42_6991, 0x6a42_698e, 0x8a42_698a, 0x2a42_6986];
const IS_ALWAYS: u32 = 0x0a42_6998;
const IS_PIPE_VIEW: u32 = 0xaa54_e710;
const IS_SUBWAY_VIEW: u32 = 0xaa54_e715;
const IS_SURFACE_VIEW: u32 = 0x0a54_e719;
const IS_PAUSED: u32 = 0x0b81_7c41;
const IS_SLOW: u32 = 0xab81_7c0b;
const IS_MEDIUM: u32 = 0xcb81_7c1b;
const IS_FAST: u32 = 0x2b81_7c27;
const IS_DRIVING: u32 = 0x8b81_7c32;
const OCC_IS_BUILDING: u32 = 0x6a43_c75d;
const OCC_IS_TRAFFIC: u32 = 0x6a40_1bba;
const OCC_IS_LANDFILL: u32 = 0x0a42_b520;
const OCC_IS_EMERGENCY: u32 = 0x0a5a_6a64;
const CELL_IS_RESIDENTIAL: u32 = 0x8a53_e23e;
const CELL_IS_COMMERCIAL: u32 = 0xca53_e243;
const CELL_IS_ROAD: u32 = 0xea42_98fc;

#[derive(Default)]
struct Lighting {
    night: Cell<bool>,
}
impl Object for Lighting {}
impl FakeLightingManagerInterface for Lighting {
    fn is_night(&self) -> bool {
        self.night.get()
    }
}

#[derive(Default)]
struct View3D {
    level: Cell<i32>,
}
impl Object for View3D {}
impl FakeView3DWinInterface for View3D {
    fn get_current_view_level(&self) -> i32 {
        self.level.get()
    }
}

#[derive(Default)]
struct ViewUtilities {
    zoom: Cell<i32>,
}
impl av_api::Object for ViewUtilities {}
impl FakeViewUtilitiesInterface for ViewUtilities {
    fn zoom(&self) -> i32 {
        self.zoom.get()
    }
}

#[derive(Default)]
struct Simulator {
    paused: Cell<bool>,
    emergency: Cell<bool>,
    speed: Cell<i32>,
}
impl Object for Simulator {}
impl FakeSimulatorInterface for Simulator {
    fn is_paused(&self) -> bool {
        self.paused.get()
    }
    fn is_emergency_paused(&self) -> bool {
        self.emergency.get()
    }
    fn get_sim_speed(&self) -> i32 {
        self.speed.get()
    }
}

#[derive(Default)]
struct Vehicles {
    driving: Cell<bool>,
}
impl Object for Vehicles {}
impl FakeAutomataManagerInterface for Vehicles {
    fn is_driving_mode(&self) -> bool {
        self.driving.get()
    }
}

/// A zone manager whose every cell has the stored zone type; it counts `GetZoneType`.
#[derive(Default)]
struct Zones {
    zone: Cell<i32>,
    asked: Cell<u32>,
}
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, _x: i32, _z: i32) -> i32 {
        self.asked.set(self.asked.get() + 1);
        self.zone.get()
    }
}

/// A zone developer that answers `ExistsNetworkOfType` for one network type and records the calls.
#[derive(Default)]
struct Networks {
    road_at: Cell<Option<(i32, i32)>>,
    calls: std::cell::RefCell<Vec<(i32, i32, u32)>>,
}
impl Object for Networks {}
impl FakeZoneDeveloperInterface for Networks {
    fn exists_network_of_type(&self, x: i32, z: i32, ty: u32) -> bool {
        self.calls.borrow_mut().push((x, z, ty));
        ty == 1 && self.road_at.get() == Some((x, z))
    }
}

/// An occupant with a type and occupant groups; a building answers BuildingOccupantInterface too.
struct Occupant {
    me: Weak<Occupant>,
    ty: u32,
    groups: Vec<u32>,
    building: bool,
}
impl Occupant {
    // A test double handed out as the occupant interface, not `Self`.
    #[allow(clippy::new_ret_no_self)]
    fn new(ty: u32, groups: &[u32], building: bool) -> Rc<dyn OccupantInterface> {
        Rc::new_cyclic(|me| Occupant { me: me.clone(), ty, groups: groups.to_vec(), building })
    }
}
impl Object for Occupant {
    framework::interfaces! { Occupant {
        dyn OccupantInterface,
        dyn BuildingOccupantInterface => |o| if o.building { o.me.upgrade().map(|m| m as Rc<dyn BuildingOccupantInterface>) } else { None },
        dyn Object,
    } }
}
impl FakeOccupantInterface for Occupant {
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        if self.building { self.me.upgrade().map(|m| m as Rc<dyn BuildingOccupantInterface>) } else { None }
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.groups.contains(&group)
    }
}
impl FakeBuildingOccupantInterface for Occupant {}

fn world(b: av_testkit::WorldBuilder) -> World {
    b.classes(av_audio::CLASSES).build()
}

fn handle(w: &World, clsid: u32) -> Rc<dyn AmbienceHandleFilter> {
    w.create::<dyn AmbienceHandleFilter>(clsid).unwrap_or_else(|| panic!("handle filter 0x{clsid:08x}"))
}

/// Behaviour: the day and night ambiences follow the lighting manager: `IsNight` answers the lighting manager's `IsNight`, `IsDay` the opposite; the filter keeps no state between calls.
/// Why: crickets and the night city loops play only at night, birds and traffic by day; the switch happens when the lighting manager turns the lights on.
#[test]
fn day_and_night_follow_the_lighting_manager() {
    let night = original!("cAmbienceFilterIsNight::IsTrue", "SL::spLightingManager->IsNight() (+0x48)");
    let day = original!("cAmbienceFilterIsDay::IsTrue", "IsNight() ^ 1");
    let lighting = Rc::new(Lighting::default());
    let w = world(World::builder().lighting_manager(lighting.clone()));
    let (d, n) = (handle(&w, IS_DAY), handle(&w, IS_NIGHT));
    assert!(d.is_true() && !n.is_true(), "by day: {day} / {night}");
    lighting.night.set(true);
    assert!(!d.is_true(), "{day}");
    assert!(n.is_true(), "{night}");
}

/// Behaviour: the five zoom filters each answer for one zoom of the view utilities: Zoom1 for zoom 0 (the farthest) up to Zoom5 for zoom 4 (the closest), never two at once.
/// Why: the ambience layers pick the close-up loops (people, single cars) at the near zooms and the city hum at the far ones.
#[test]
fn each_zoom_filter_answers_for_one_zoom() {
    let zoom5 = original!("cAmbienceFilterIsZoom5::IsTrue", "zoom (+0x14 of SL::spViewUtilities) == 4");
    let zoom1 = original!("cAmbienceFilterIsZoom1::IsTrue", "zoom == 0");
    let vu = Rc::new(ViewUtilities::default());
    let w = world(World::builder().view_utilities(vu.clone()));
    let filters: Vec<_> = IS_ZOOM.iter().map(|c| handle(&w, *c)).collect();
    for zoom in 0..5 {
        vu.zoom.set(zoom);
        let on: Vec<bool> = filters.iter().map(|f| f.is_true()).collect();
        let want: Vec<bool> = (0..5).map(|i| i == zoom).collect();
        assert_eq!(on, want, "zoom {zoom}: Zoom{} only ({zoom1} .. {zoom5})", zoom + 1);
    }
}

/// Behaviour: the view-level filters answer the current 3D view level: surface for level 1, subway for 2, pipes for 3.
/// Why: the underground views mute the surface ambience and play the pipe and subway loops.
#[test]
fn view_level_filters_follow_the_view() {
    let pipe = original!("cAmbienceFilterIsPipeView::IsTrue", "GetCurrentViewLevel() == 3");
    let subway = original!("cAmbienceFilterIsSubwayView::IsTrue", "GetCurrentViewLevel() == 2");
    let surface = original!("cAmbienceFilterIsSurfaceView::IsTrue", "GetCurrentViewLevel() == 1");
    let view = Rc::new(View3D::default());
    let w = world(World::builder().view3d(view.clone()));
    let (p, s, f) = (handle(&w, IS_PIPE_VIEW), handle(&w, IS_SUBWAY_VIEW), handle(&w, IS_SURFACE_VIEW));
    for (level, want) in
        [(1, [false, false, true]), (2, [false, true, false]), (3, [true, false, false]), (0, [false; 3])]
    {
        view.level.set(level);
        assert_eq!([p.is_true(), s.is_true(), f.is_true()], want, "level {level}: {pipe} / {subway} / {surface}");
    }
}

/// Behaviour: the sim-speed filters: Paused only for a player pause (paused and not an emergency pause); Slow, Medium and Fast for the speeds 0, 1 and 2 of `GetSimSpeed`, whatever the pause.
/// Why: the paused city plays its quiet loop; a disaster's emergency pause keeps the disaster's sounds instead.
#[test]
fn sim_speed_filters_follow_the_simulator() {
    let paused = original!("cAmbienceFilterIsSimSpeedPaused::IsTrue", "IsPaused() && !IsEmergencyPaused()");
    let speed = original!("cAmbienceFilterIsSimSpeedSlow::IsTrue", "GetSimSpeed() == 0 (Medium 1, Fast 2)");
    let sim = Rc::new(Simulator::default());
    let w = world(World::builder().simulator(sim.clone()));
    let p = handle(&w, IS_PAUSED);
    let speeds = [handle(&w, IS_SLOW), handle(&w, IS_MEDIUM), handle(&w, IS_FAST)];
    assert!(!p.is_true(), "{paused}");
    sim.paused.set(true);
    assert!(p.is_true(), "{paused}");
    sim.emergency.set(true);
    assert!(!p.is_true(), "an emergency pause is not the player's: {paused}");
    for s in 0..4 {
        sim.speed.set(s);
        let on: Vec<bool> = speeds.iter().map(|f| f.is_true()).collect();
        assert_eq!(on, (0..3).map(|i| i == s).collect::<Vec<_>>(), "speed {s}: {speed}");
    }
}

/// Behaviour: `DrivingMode` answers the vehicle manager's `IsDrivingMode`; Always is always true.
/// Why: while the player drives a car the ambience switches to the driving loops.
#[test]
fn driving_mode_and_always() {
    let driving = original!("cAmbienceFilterIsDrivingMode::IsTrue", "SL::spVehicleManager->IsDrivingMode()");
    let always = original!("cAmbienceFilterIsAlways::IsTrue", "true");
    let vm = Rc::new(Vehicles::default());
    let w = world(World::builder().vehicle_manager(vm.clone()));
    let d = handle(&w, IS_DRIVING);
    assert!(!d.is_true(), "{driving}");
    vm.driving.set(true);
    assert!(d.is_true(), "{driving}");
    assert!(handle(&w, IS_ALWAYS).is_true(), "{always}");
}

/// Behaviour: the zone cell filters ask the zone manager's `GetZoneType`: residential for the zone types 1..=3, commercial for 4..=6. A filter remembers its last cell and answer and asks again only for another cell, so a zone change on the same cell is not seen until another cell is asked.
/// Why: the ambience manager walks the cells around the camera every update; the cache means a zone change is heard one cell later.
#[test]
fn zone_cell_filters_answer_and_cache_the_last_cell() {
    let residential = original!("cAmbienceCellFilterIsResidential::IsTrueCell", "GetZoneType(x, z) - 1 < 3 (unsigned)");
    let cache = original!(
        "cAmbienceCellFilterIsResidential::IsTrueCell",
        "same x, z as the last call answers the stored result"
    );
    let commercial = original!("cAmbienceCellFilterIsCommercial::IsTrueCell", "GetZoneType - 4 < 3");
    let zones = Rc::new(Zones::default());
    let w = world(World::builder().zone_manager(zones.clone()));
    let r = w.create::<dyn AmbienceCellFilter>(CELL_IS_RESIDENTIAL).expect("residential cell filter");
    let c = w.create::<dyn AmbienceCellFilter>(CELL_IS_COMMERCIAL).expect("commercial cell filter");
    for (i, (zone, res, com)) in
        [(0, false, false), (1, true, false), (3, true, false), (4, false, true), (6, false, true), (7, false, false)]
            .into_iter()
            .enumerate()
    {
        zones.zone.set(zone);
        let x = i.trunc::<i32>() + 1;
        assert_eq!(r.is_true_cell(x, 5), res, "zone {zone}: {residential}");
        assert_eq!(c.is_true_cell(x, 5), com, "zone {zone}: {commercial}");
    }
    let asked = zones.asked.get();
    zones.zone.set(1);
    assert!(!r.is_true_cell(6, 5), "same cell, cached answer (zone 7): {cache}");
    assert_eq!(zones.asked.get(), asked, "no GetZoneType for the cached cell: {cache}");
    assert!(r.is_true_cell(6, 6), "another cell asks again: {cache}");
}

/// Behaviour: the road cell filter asks the zone developer's `ExistsNetworkOfType` for network type 1 (road) on the cell, twice (once for the cache, once for the answer).
/// Why: the road loops (traffic hiss) play where the cells around the camera hold roads.
#[test]
fn road_cell_filter_asks_for_network_type_one() {
    let road =
        original!("cAmbienceCellFilterIsRoad::IsTrueCell", "ExistsNetworkOfType(x, z, 1), called twice on a miss");
    let nets = Rc::new(Networks::default());
    nets.road_at.set(Some((3, 4)));
    let w = world(World::builder().zone_developer(nets.clone()));
    let f = w.create::<dyn AmbienceCellFilter>(CELL_IS_ROAD).expect("road cell filter");
    assert!(f.is_true_cell(3, 4), "{road}");
    assert_eq!(*nets.calls.borrow(), vec![(3, 4, 1), (3, 4, 1)], "{road}");
    assert!(!f.is_true_cell(5, 4), "{road}");
}

/// Behaviour: the occupant filters classify an occupant: Building when it provides the building-occupant interface; Traffic when it is in group 0x4002 and not in 0x4005; Landfill by its type 0x6a11bd2b; `EmergencyVehicle` when it is in any of the groups 16898, 16936, 16913.
/// Why: the ambience manager tracks the occupants these filters pick and plays their sounds (sirens on emergency vehicles, the landfill's trucks, the traffic loops).
#[test]
fn occupant_filters_classify_occupants() {
    let building = original!("cAmbienceOccupantFilterIsBuilding::IsTrueOccupant", "QI cISC4BuildingOccupant");
    let traffic = original!(
        "cAmbienceOccupantFilterIsTraffic::IsTrueOccupant",
        "IsOccupantGroup(0x4002) && !IsOccupantGroup(0x4005)"
    );
    let landfill = original!("cAmbienceOccupantFilterIsLandfill::IsTrueOccupant", "GetType() == 0x6a11bd2b");
    let emergency = original!(
        "cAmbienceOccupantFilterIsEmergencyVehicle::IsTrueOccupant",
        "IsOccupantGroup 16898 || 16936 || 16913"
    );
    let w = world(World::builder());
    let make = |c: u32| w.create::<dyn AmbienceOccupantFilter>(c).unwrap_or_else(|| panic!("0x{c:08x}"));
    let (b, t, l, e) = (make(OCC_IS_BUILDING), make(OCC_IS_TRAFFIC), make(OCC_IS_LANDFILL), make(OCC_IS_EMERGENCY));
    let house = Occupant::new(0x2781_28a0, &[], true);
    let car = Occupant::new(0, &[0x4002], false);
    let parked = Occupant::new(0, &[0x4002, 0x4005], false);
    let dump = Occupant::new(0x6a11_bd2b, &[], false);
    let ambulance = Occupant::new(0, &[16936], false);
    assert!(b.is_true_occupant(Some(&house)), "{building}");
    assert!(!b.is_true_occupant(Some(&car)), "{building}");
    assert!(t.is_true_occupant(Some(&car)), "{traffic}");
    assert!(!t.is_true_occupant(Some(&parked)), "{traffic}");
    assert!(!t.is_true_occupant(Some(&house)), "{traffic}");
    assert!(l.is_true_occupant(Some(&dump)), "{landfill}");
    assert!(!l.is_true_occupant(Some(&house)), "{landfill}");
    assert!(e.is_true_occupant(Some(&ambulance)), "{emergency}");
    assert!(!e.is_true_occupant(Some(&car)), "{emergency}");
}
