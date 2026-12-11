//! A landfill zone drawn with the Garbage menu's zone tool gives the city garbage capacity and
//! takes some of the garbage the city produces.
//!
//! Boots its own game in a child process and skips without game data. Thresholds are directional
//! (greater than zero): the original's behaviour, not the port's numbers. Compare with
//! tests/areas_more.rs, where a city with no landfill landfills none of its garbage.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, Menu, Net, e2e_test, ids, original};

/// The landfill zone item of the Garbage menu: the item id is the PlaceZone type 14 (landfill),
/// like the other zone items (ids::zone; scenarios/lua/play.lua, mayor.lua "ZoneLandfillTool").
const LANDFILL: (Menu, u32) = (Menu::Garbage, 14);

/// Zones the box with the zone tool of `it` (a press-drag-release on two corner cells).
fn zone_box(g: &Game, it: (Menu, u32), a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::ZONE),
        format!("the tool is {:?} after picking the zone {:?}", g.current_tool(), it),
    )?;
    g.drag_cells(&[a, b])?;
    g.cancel()
}

e2e_test!(
    /// A landfill zone beside the grown Basic city, after four months, gives a garbage capacity above zero and landfills garbage, which the same city without it does not.
    /// Four months because the garbage takes three month ends to reach the landfilled counter: the end of month 1 makes the zone's capacity available, month 2 collects garbage into the supply, the end of month 3 moves the supply into the landfill, and the end of month 4 copies that month's total to the previous-month value `GetGarbageLandfilledPrevMonth` reads.
    fn landfill_zone_adds_capacity_and_takes_garbage(g) {
        let zoned = original!("cSC4ViewInputControlZone::OnMouseUpL", "releasing the zone tool paints the picked zone type (landfill, 14) on the dragged cells");
        let cap = original!("cISC4PollutionSimulator::GetGarbageCapacity", "the garbage capacity is what the landfill tiles (and disposal buildings) can hold; zero with none");
        let taken = original!("cISC4PollutionSimulator::GetGarbageLandfilledPrevMonth", "the garbage the landfills took in the previous month, from what the city produced");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.show_cells(14, 26, 28, 40)?;
        g.ensure(g.city().garbage_capacity()? == 0, "the Basic city has garbage capacity before any landfill")?;
        let area = Area::new(18, 30, 22, 34);
        // Only road-connected landfill zones count toward capacity: the monthly sum of available capacity covers just the `connected` zones, so a road runs along the box's top edge and across the city's streets.
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(14, 29), (28, 29)])?;
        g.cancel()?;
        zone_box(g, LANDFILL, (area.x1, area.z1), (area.x2, area.z2))?;
        let got = g.city().zones_in(area)?;
        g.ensure(
            got.values().any(|z| *z == Zone::Landfill),
            format!("{zoned}: the box {area:?} reads back {got:?}, no landfill cell"),
        )?;
        g.run_months(4)?;
        let capacity = g.city().garbage_capacity()?;
        g.ensure(capacity > 0, format!("{cap}: the garbage capacity is {capacity} with a landfill zone"))?;
        let produced = g.city().garbage_produced_prev_month()?;
        g.ensure(produced > 0, format!("the city produced no garbage ({produced})"))?;
        let landfilled = g.city().garbage_landfilled_prev_month()?;
        g.ensure(landfilled > 0, format!("{taken}: nothing landfilled with a landfill zone (capacity {capacity}, produced {produced})"))?;
        g.check_invariants()
    }
);
