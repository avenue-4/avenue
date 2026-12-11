//! Chaotic but realistic player input: tools cancelled half way, facings cycled, drags over the map
//! edges, dialogs opened one after another, the query tools on real lots and roads, every zoom and
//! rotation of the camera and the data view tabs.
//!
//! What must hold: no panic, no tool or modal window left over after Esc, `check_state` after the
//! chaos, and the city still simulating, saving and reloading the same.
//!
//! Each test boots its own game in a child process and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::{Btn, Game, Net, Op, Template, e2e_test, ids};
use common::{QUERY_TOOL, camera, click_cell, close_dialogs, hover_path, lots_in, zone_box};

/// The options strip's Graphic and Audio buttons (shown by the main panel's "..." button, which is
/// the same window as `ids::tab::VIEWS`).
const STRIP_GRAPHIC: &str = "0x098f4f6c";
const STRIP_AUDIO: &str = "0xa98f4f88";
/// The budget sheet's close buttons (the small and the expanded one).
const BUDGET_CLOSE: [&str; 2] = ["0x4a5bb1b5", "0x6a5bb0fb"];
/// The info panel's Advisors button.
const ADVISORS: &str = "0xe9889775/0x49edf9b7";

/// Esc leaves no modal window behind.
fn ensure_clean(g: &Game, what: &str) -> Result<(), String> {
    g.ensure(g.modal().is_none(), format!("{what}: modal window {:?} is still open", g.modal()))
}

/// Shows the Mayor tab until `target` is on screen.
fn show_mayor_target(g: &Game, target: &str) -> Result<(), String> {
    for _ in 0..2 {
        if g.visible(target) {
            return Ok(());
        }
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(3);
    }
    g.ensure(g.visible(target), format!("{target} is not on screen after the Mayor tab"))
}

/// Shows the options strip until `button` is on screen (the "..." button toggles the strip).
fn show_strip_button(g: &Game, button: &str) -> Result<(), String> {
    for _ in 0..2 {
        if g.visible(button) {
            return Ok(());
        }
        g.tap_path(ids::tab::VIEWS)?;
        g.hover(0, 0)?;
        g.frames(4);
    }
    g.ensure(g.visible(button), format!("the strip button {button} is not on screen"))
}

e2e_test!(
    /// Esc in the middle of the road tool, the four facings of a power plant and zone drags over the
    /// corners and edges of the map: nothing panics, Esc cancels a pending road drag before it drops
    /// the tool, no modal is left.
    fn drag_cancel_rotate_and_edge_bounds_stay_sound(g) {
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(50_000_000)?;
        let (w, h) = g.city().size_cells()?;
        let (w, h) = (w as i32, h as i32);
        g.show_cells(0, 0, w - 1, h - 1)?;

        // The road tool hovered over the corners and edges, then cancelled with a drag pending.
        g.pick_net(Net::Road)?;
        hover_path(g, &[(0, 0), (w - 1, 0), (w - 1, h - 1), (0, h - 1), (0, 0)])?;
        let a = g.cell_point(2, 2)?;
        let b = g.cell_point(w / 2, 2)?;
        g.schedule(vec![
            (0, Op::Move(a.0, a.1)),
            (2, Op::Button(Btn::Left, true)),
            (1, Op::Move(b.0, b.1)),
            (1, Op::Move(b.0, b.1)),
        ])?;
        g.settle(4)?;
        g.cancel()?;
        g.schedule(vec![(1, Op::Button(Btn::Left, false))])?;
        g.settle(4)?;
        // The first Esc cancels only the drag: the tool stays and the release builds nothing.
        g.ensure(
            g.current_tool().as_deref() == Some(ids::tool::NETWORK),
            format!("the first Esc dropped the network tool: {:?}", g.current_tool()),
        )?;
        let built = g.net_cells_of(Net::Road, Area::new(0, 0, w - 1, h - 1))?;
        g.ensure(built.is_empty(), format!("the cancelled drag built {} road cells", built.len()))?;
        // The second Esc drops the tool.
        g.cancel()?;
        g.ensure(
            g.current_tool().as_deref() != Some(ids::tool::NETWORK),
            format!("the network tool is still current after the second Esc: {:?}", g.current_tool()),
        )?;
        ensure_clean(g, "after the road tool Esc")?;
        g.check_state()?;

        // A coal power plant: all four facings, hovered near the edges, then cancelled.
        g.pick_item(ids::lot::COAL_POWER)?;
        for turn in 0..4 {
            g.key("home")?;
            hover_path(g, &[(6, 6 + turn), (w - 8, h - 8 - turn)])?;
        }
        g.cancel()?;
        g.ensure(
            g.current_tool().as_deref() != Some(ids::tool::PLACE_LOT),
            format!("the lot tool is still current after Esc: {:?}", g.current_tool()),
        )?;
        ensure_clean(g, "after the power plant Esc")?;

        // Zones dragged over the four corners and the first row.
        zone_box(g, ids::zone::RES_LOW, (0, 0), (3, 3))?;
        zone_box(g, ids::zone::RES_LOW, (w - 4, 0), (w - 1, 3))?;
        zone_box(g, ids::zone::RES_LOW, (0, h - 4), (3, h - 1))?;
        zone_box(g, ids::zone::RES_LOW, (w - 4, h - 4), (w - 1, h - 1))?;
        zone_box(g, ids::zone::RES_LOW, (0, 0), (w - 1, 0))?;
        ensure_clean(g, "after the edge zones")?;
        g.check_state()?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The budget sheet, the advisors and the options dialogs opened one after another and closed
    /// with Esc: no modal window sticks and the city goes on for a month.
    fn dialog_switching_and_modal_close_never_stick(g) {
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let date0 = g.date()?;

        for round in 0..2 {
            // The budget sheet, small then expanded.
            show_mayor_target(g, ids::budget::BUTTON)?;
            g.tap_path(ids::budget::BUTTON)?;
            if g.visible(ids::budget::EXPAND) {
                g.tap_path(ids::budget::EXPAND)?;
            }
            // Switch away without closing the sheet: the advisors window.
            show_mayor_target(g, ADVISORS)?;
            g.tap_then(ADVISORS, &close_dialogs())?;
            ensure_clean(g, &format!("round {round}: after the advisors"))?;
            // The options dialogs, each closed by whatever modal is on top.
            for button in [STRIP_GRAPHIC, STRIP_AUDIO] {
                show_strip_button(g, button)?;
                g.tap_then(button, &close_dialogs())?;
                g.hover(1000, 20)?;
                g.frames(4);
                ensure_clean(g, &format!("round {round}: after {button}"))?;
            }
            for close in BUDGET_CLOSE {
                if g.visible(close) {
                    g.tap_path(close)?;
                }
            }
            g.cancel()?;
            ensure_clean(g, &format!("round {round}: after Esc"))?;
        }

        g.run_months(1)?;
        let date1 = g.date()?;
        g.ensure(date1.month_index() > date0.month_index(), format!("the city did not advance: {date0:?} -> {date1:?}"))?;
        g.check_state()?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The query tool on a grown residential lot and on a road, the route query on a road: each is
    /// cancelled with Esc and the city is unchanged.
    fn query_and_route_query_on_grown_city(g) {
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.pause();
        g.frames(3);
        let zone = Area::new(12, 6, 15, 40);
        let Some(lot) = lots_in(g, zone)?.into_iter().find(|l| l.zone.is_residential() && l.building.is_some()) else {
            return g.err("the Basic city has no built residential lot in 12..15 x 6..40");
        };
        let roads = g.net_cells_of(Net::Road, Area::new(11, 6, 11, 40))?;
        let Some(road) = roads.first().cloned() else {
            return g.err("the Basic city has no road cell on x=11");
        };
        let lots0 = g.city().lot_count()?;
        g.show_cells(8, 6, 16, 30)?;

        let r = g.k.exec("QueryTool");
        g.ensure(r.status == 0, format!("QueryTool: status {}", r.status))?;
        g.frames(3);
        g.ensure(
            g.current_tool().as_deref() == Some(QUERY_TOOL),
            format!("the tool is {:?} after QueryTool", g.current_tool()),
        )?;
        hover_path(g, &[(lot.x - 1, lot.z), (lot.x, lot.z), (road.x, road.z)])?;
        click_cell(g, lot.x, lot.z)?;
        click_cell(g, road.x, road.z)?;
        g.cancel()?;
        ensure_clean(g, "after the query tool")?;

        let r = g.k.exec("TrafficQueryTool");
        g.ensure(r.status == 0, format!("TrafficQueryTool: status {}", r.status))?;
        g.frames(3);
        hover_path(g, &[(road.x, road.z + 1), (road.x, road.z)])?;
        click_cell(g, road.x, road.z)?;
        g.cancel()?;
        ensure_clean(g, "after the route query")?;
        g.ensure(
            g.current_tool().as_deref() != Some(QUERY_TOOL),
            format!("the query tool is still current after Esc: {:?}", g.current_tool()),
        )?;
        g.ensure(g.city().lot_count()? == lots0, "querying changed the number of lots")?;
        g.check_state()?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Every zoom level at every rotation, zoom in and out, the data view tab and the underground
    /// views, with sim days drawn in between: the camera stays valid and nothing panics.
    fn all_data_views_and_zoom_rotations_render_cleanly(g) {
        g.basic_city()?;
        g.set_draw_while_running(true);
        for _ in 0..4 {
            for k in ["1", "2", "3", "4", "5"] {
                g.key(k)?;
                g.frames(3);
                let (zoom, rot) = camera().ok_or("no camera")?;
                g.ensure((0..=5).contains(&zoom) && (0..4).contains(&rot), format!("camera ({zoom}, {rot}) after key {k}"))?;
            }
            g.key("equal")?;
            g.key("minus")?;
            g.key("pageup")?;
            g.frames(3);
            g.run_days(1)?;
        }
        g.key("pagedown")?;
        g.key("3")?;

        // The data views tab and back, then the underground views (the subway and pipe tools).
        g.tap_path(ids::tab::VIEWS)?;
        g.frames(5);
        g.run_days(1)?;
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(5);
        for net in [Net::Subway, Net::Pipe, Net::Road] {
            g.pick_net(net)?;
            g.frames(3);
            g.run_days(1)?;
            g.cancel()?;
        }
        g.set_draw_while_running(false);
        ensure_clean(g, "after the views")?;
        g.check_state()?;
        g.check_invariants()
    }
);
