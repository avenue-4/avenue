//! With no mod the host is inert: every site is one branch and gives the neutral answer.

use av_mods::{Mods, Order, WorldView};
use avenue_mod_api::{
    CellXZ, Date, DayEvent, Edge, EdgeDensityEvent, Flow, Hook, LotConfigId, MonthEvent, PlaceLotEvent,
    SystemAgentEvent, SystemId, TickEvent, ZoneType,
};

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> avenue_mod_api::Money {
        avenue_mod_api::Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (0, 0)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: avenue_mod_api::ObjRef) -> Option<u64> {
        None
    }
}

#[test]
fn no_hook_is_wanted() {
    let mods = Mods::none();
    for hook in Hook::ALL {
        assert!(!mods.wants(hook), "{hook:?}");
    }
}

#[test]
fn every_kind_of_site_gives_the_neutral_answer_and_no_command() {
    let mut mods = Mods::none();
    let mut out: Vec<Order> = Vec::new();
    let cell = CellXZ { x: 1, z: 2 };
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    mods.day_ready(&World, &mut DayEvent { date: Date::default() }, &mut out);
    let lot = PlaceLotEvent { lot: LotConfigId(1), cell, zone: ZoneType(1) };
    assert_eq!(mods.place_lot(&World, &mut lot.clone(), &mut out), Flow::Continue);
    let density = EdgeDensityEvent { cell, from: Edge::West, to: Edge::East, travel: 0, both: false };
    assert_eq!(mods.edge_density(&World, &density), None);
    let agent = SystemAgentEvent { system: SystemId(7), agent: 0 };
    assert_eq!(mods.system_agent(&World, &agent, &mut out), None);
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn a_tick_does_nothing_and_nothing_is_saved() {
    let mut mods = Mods::none();
    let mut out = Vec::new();
    mods.tick(&World, &mut TickEvent { date: Date::default(), speed: 1 }, 10.0, &mut out);
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(mods.city_saving(), [] as [av_mods::SavedRecord; 0]);
    assert!(!mods.has_parts());
    assert!(!mods.replaces(SystemId(1)));
    assert_eq!(mods.rows(), [] as [av_mods::ModRow; 0]);
    assert!(mods.problems().is_empty());
    assert_eq!(mods.load_order(), [] as [av_mods::ModId; 0]);
}
