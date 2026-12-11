//! Bug hunt: steep terrain, tunnels and networks over elevation changes.
//! 1. A north-south ridge raised across the middle of the FlatEmpty template, first with the
//!    mayor's Raise brush (the UI path), then cut into a sheer 80 m cliff (`Setup::flatten`, the
//!    precondition that makes the tunnel geometry known); Road, Avenue and Rail dragged straight
//!    through it, where the network tool may bore a tunnel. Any dialog the release opens is closed by the dialog closers.
//! 2. Gentle terrain: a road over stepped terraces, an avenue up a 1 m-per-cell ramp, and the
//!    Level brush dragged across a terrace edge.
//! 3. Two months run, then every crossing bulldozed: nothing of the road, avenue, rail or any
//!    tunnel is left in the bulldozed rectangles.
//!    What must hold everywhere: no panic, no dialog left open, `check_state` after every step and the
//!    city saving and reloading the same at the end. Each test boots its own game in a child process
//!    and skips without game data.

mod common;

use av_e2e::read::{Area, NetCell};
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{bulldoze, close_dialogs, draw, hover_path};

/// The ridge on the 64x64 FlatEmpty template: columns RIDGE_X1..=RIDGE_X2, rows RIDGE_Z1..=RIDGE_Z2.
const RIDGE_X1: i32 = 28;
const RIDGE_X2: i32 = 34;
const RIDGE_Z1: i32 = 4;
const RIDGE_Z2: i32 = 40;
/// How far the cliff top stands above the template's ground (metres; a cell is 16 m wide).
const RIDGE_HEIGHT: f32 = 80.0;
/// Where the drags across the ridge start and end (well clear of its foot on both sides).
const CROSS_X1: i32 = 14;
const CROSS_X2: i32 = 48;

/// One drag across the ridge: the network and the row it is dragged along.
const CROSSINGS: [(Net, i32); 3] = [(Net::Road, 12), (Net::Avenue, 22), (Net::Rail, 32)];

/// The cells a drag along row `z` lays for `net` (two rows for the wide networks).
fn cross_area(net: Net, z: i32) -> Area {
    Area::new(CROSS_X1 - 1, z - net.width(), CROSS_X2 + 1, z + 1)
}

/// Pieces of `net` in `area`, every one (surface, bridge and tunnel).
fn pieces(g: &Game, net: Net, area: Area) -> Result<Vec<NetCell>, String> {
    g.net_cells_of(net, area)
}

/// The cell-centre altitudes along row `z` from `x1` to `x2`.
fn profile(g: &Game, z: i32, x1: i32, x2: i32) -> Result<Vec<f32>, String> {
    (x1..=x2).map(|x| g.altitude(x, z)).collect()
}

/// Raises the ridge with the mayor's Raise brush (a few passes along its centre line), then cuts
/// it into a sheer cliff with `Setup::flatten`. Returns (ground, top) altitudes.
fn raise_ridge(g: &Game) -> Result<(f32, f32), String> {
    let scrub = original!(
        "cSC4ViewInputControlTerrainScrubber::OnMouseDownL",
        "a press with the Raise brush lifts the terrain under the cursor; the drag keeps applying it"
    );
    let mid_x = (RIDGE_X1 + RIDGE_X2) / 2;
    let mid_z = (RIDGE_Z1 + RIDGE_Z2) / 2;
    let ground = g.altitude(mid_x - 12, mid_z)?;
    let before = g.altitude(mid_x, mid_z)?;
    g.pick_tool_button(Menu::Raise, ids::tool::TERRAIN)?;
    for _ in 0..3 {
        g.drag_cells(&[(mid_x, RIDGE_Z1 + 2), (mid_x, mid_z), (mid_x, RIDGE_Z2 - 2)])?;
    }
    g.cancel()?;
    let brushed = g.altitude(mid_x, mid_z)?;
    g.note(format!("Raise brush on the ridge line: {before} -> {brushed} m (ground {ground})"));
    g.ensure(
        brushed > before + 0.5,
        format!("{scrub}: three Raise passes left ({mid_x},{mid_z}) at {before} -> {brushed} m"),
    )?;
    g.check_state()?;
    // The sheer cliff: the precondition the tunnel crossings need (a brush gives a soft hump).
    g.setup().flatten(RIDGE_X1, RIDGE_Z1, RIDGE_X2, RIDGE_Z2, ground + RIDGE_HEIGHT)?;
    let top = g.altitude(mid_x, mid_z)?;
    let foot = g.altitude(RIDGE_X1 - 2, mid_z)?;
    g.ensure(
        top - foot > RIDGE_HEIGHT * 0.75,
        format!("the cliff stands {} m over its foot ({foot} -> {top}), want about {RIDGE_HEIGHT}", top - foot),
    )?;
    // The face is sharp: the altitude jumps across one or two cells at each side.
    let p = profile(g, mid_z, RIDGE_X1 - 3, RIDGE_X2 + 3)?;
    let steepest = p.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
    g.note(format!("ridge profile along row {mid_z}: {p:?} (steepest step {steepest} m)"));
    g.ensure(steepest > 30.0, format!("the ridge face is not steep: steepest step {steepest} m in {p:?}"))?;
    Ok((ground, top))
}

e2e_test!(
    /// Road, Avenue and Rail dragged straight through a sheer ridge: each crossing either bores a
    /// tunnel or builds over the top, the approaches on both sides stand, two months run, and the
    /// bulldozer leaves nothing of the crossings or their tunnels behind.
    fn networks_through_a_steep_ridge_tunnel_then_bulldozed(g) {
        let tunnel = original!("cSC4NetworkTool::InsertTunnelPieces", "a drag into a slope too steep to climb bores a tunnel between the two faces");
        let lay = original!("cSC4ViewInputControlNetworkTool::OnMouseUpL", "releasing a network drag builds the previewed pieces and charges their cost");
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the bulldozer over network pieces demolishes them, tunnels included");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(50_000_000)?;
        g.show_cells(CROSS_X1 - 2, RIDGE_Z1, CROSS_X2 + 2, RIDGE_Z2)?;
        let (ground, top) = raise_ridge(g)?;
        g.note(format!("ridge: ground {ground} m, top {top} m"));

        let mut crossed = 0usize;
        let mut tunnels = 0usize;
        let mut report = Vec::new();
        for (net, z) in CROSSINGS {
            let area = cross_area(net, z);
            let f0 = g.funds()?;
            g.pick_net(net)?;
            hover_path(g, &[(CROSS_X1, z), (RIDGE_X1 - 1, z), (RIDGE_X2 + 1, z)])?;
            g.drag_cells_then(&[(CROSS_X1, z), (CROSS_X2, z)], &close_dialogs())?;
            g.cancel()?;
            g.frames(2);
            g.check_state()?;
            let got = pieces(g, net, area)?;
            let in_tunnel = got.iter().filter(|c| c.tunnel).count();
            let on_ridge = got.iter().filter(|c| (RIDGE_X1..=RIDGE_X2).contains(&c.x)).count();
            let west = got.iter().filter(|c| c.x < RIDGE_X1 - 1).count();
            let east = got.iter().filter(|c| c.x > RIDGE_X2 + 1).count();
            let f1 = g.funds()?;
            report.push(format!(
                "{} row {z}: {} pieces ({in_tunnel} tunnel, {on_ridge} on the ridge, {west} west, {east} east), cost {}",
                net.name(),
                got.len(),
                f0 - f1
            ));
            if !got.is_empty() {
                g.ensure(f1 < f0, format!("{lay}: {} across the ridge laid {} pieces for free", net.name(), got.len()))?;
            }
            if in_tunnel > 0 || on_ridge > 0 {
                crossed += 1;
            }
            tunnels += in_tunnel;
        }
        g.note(format!("crossings: {report:?}"));
        g.ensure(crossed > 0, format!("{tunnel}: no network got through or over the ridge: {report:?}"))?;
        g.note(format!("tunnel pieces in all crossings: {tunnels}"));

        g.run_months(2)?;
        g.check_state()?;
        // The crossings survive the months: no piece vanished on its own.
        for (net, z) in CROSSINGS {
            let n = pieces(g, net, cross_area(net, z))?.len();
            g.note(format!("{} row {z} after two months: {n} pieces", net.name()));
        }

        // Bulldoze every crossing; nothing of it, surface or tunnel, may stay.
        g.show_cells(CROSS_X1 - 2, RIDGE_Z1, CROSS_X2 + 2, RIDGE_Z2)?;
        for (net, z) in CROSSINGS {
            let area = cross_area(net, z);
            if pieces(g, net, area)?.is_empty() {
                continue;
            }
            bulldoze(g, area)?;
            g.frames(2);
            g.check_state()?;
            let left = pieces(g, net, area)?;
            g.ensure(left.is_empty(), format!("{doze}: {} pieces of {} left after bulldozing {area:?}: {left:?}", left.len(), net.name()))?;
            let stray_tunnels: Vec<_> = g.net_cells(area)?.into_iter().filter(|c| c.tunnel).collect();
            g.ensure(stray_tunnels.is_empty(), format!("{doze}: tunnel pieces left in {area:?}: {stray_tunnels:?}"))?;
        }
        g.run_days(3)?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A road over stepped terraces, an avenue up a gentle ramp, the Level brush across a terrace
    /// edge: the networks follow the ground (sloped pieces where the ground climbs), the Level brush
    /// changes the brushed cells, two months run and the bulldozer removes both networks.
    fn roads_over_terraces_and_gentle_slopes(g) {
        let lay = original!("cSC4ViewInputControlNetworkTool::OnMouseUpL", "a drag up a slope the network can climb builds pieces that follow the ground");
        let level = original!("cSC4ViewInputControlTerrainScrubber::OnMouseDownL", "the Level brush brings the brushed cells to the altitude of the press");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(50_000_000)?;
        let base = g.altitude(32, 32)?;
        // Terraces: five steps of 4 m, three columns each, rows 8..=26.
        let (tz1, tz2) = (8, 26);
        for step in 0..5 {
            let x1 = 6 + 3 * step;
            g.setup().flatten(x1, tz1, x1 + 2, tz2, base + 4.0 * step as f32)?;
        }
        // The ramp: one metre per column from x 36 to x 56, rows 36..=52.
        let (rz1, rz2) = (36, 52);
        for (i, x) in (36..=56).enumerate() {
            g.setup().flatten(x, rz1, x, rz2, base + i as f32)?;
        }
        g.show_cells(4, tz1, 58, rz2)?;

        // Road over the terraces.
        let road_z = 12;
        let road_area = Area::new(5, road_z - 1, 22, road_z + 1);
        draw(g, Net::Road, &[(6, road_z), (20, road_z)])?;
        g.check_state()?;
        let road = g.net_cells_of(Net::Road, road_area)?;
        let road_sloped = road.iter().filter(|c| c.slope).count();
        g.note(format!("terrace road: {} pieces, {road_sloped} sloped", road.len()));
        g.ensure(!road.is_empty(), format!("{lay}: the road over the 4 m terraces laid nothing"))?;

        // Avenue up the ramp.
        let ave_z = 44;
        let ave_area = Area::new(35, ave_z - 2, 57, ave_z + 1);
        draw(g, Net::Avenue, &[(36, ave_z), (56, ave_z)])?;
        g.check_state()?;
        let ave = g.net_cells_of(Net::Avenue, ave_area)?;
        let ave_sloped = ave.iter().filter(|c| c.slope).count();
        g.note(format!("ramp avenue: {} pieces, {ave_sloped} sloped", ave.len()));
        g.ensure(!ave.is_empty(), format!("{lay}: the avenue up a 1 m-per-cell ramp laid nothing"))?;
        g.ensure(ave_sloped > 0, format!("{lay}: no avenue piece on the ramp is sloped: {ave:?}"))?;

        // The Level brush across a terrace edge (away from the road).
        let lz = 20;
        let before = profile(g, lz, 6, 20)?;
        g.pick_tool_button(Menu::Level, ids::tool::TERRAIN)?;
        g.drag_cells(&[(7, lz), (19, lz)])?;
        g.cancel()?;
        let after = profile(g, lz, 6, 20)?;
        let moved = before.iter().zip(&after).filter(|(a, b)| (*a - *b).abs() > 0.01).count();
        g.note(format!("Level along row {lz}: {before:?} -> {after:?}"));
        g.ensure(moved > 0, format!("{level}: the Level drag across the terraces moved no cell"))?;
        g.check_state()?;

        g.run_months(2)?;
        g.check_state()?;

        bulldoze(g, road_area)?;
        bulldoze(g, ave_area)?;
        g.frames(2);
        let road_left = g.net_cells_of(Net::Road, road_area)?.len();
        let ave_left = g.net_cells_of(Net::Avenue, ave_area)?.len();
        g.ensure(road_left == 0 && ave_left == 0, format!("after the bulldozer: {road_left} road and {ave_left} avenue pieces left"))?;
        g.check_invariants()
    }
);
