//! Networks drawn like a player draws them: the build menu, the catalog row, the drag on the map. One test per network kind, each playing every shape in its own area of a new 64 x 64 city, then the slope and the bridge.
//! Asserts that: clicking the catalog item makes the network tool current; the press, the cursor moves and the release of a drag are handled by the tool, and the release commits the placement and charges its cost; the tool stays current after a drag; Esc drops it. A network kind the city has not unlocked (catalog item absent or disabled) skips its test with a "skip" line.

use av_e2e::read::Area;
use av_e2e::{Game, Menu, Net, e2e_test, ids, original};

/// One shape: strokes of cells relative to the anchor (each stroke is one press-drag-release from its first to its last cell: the network tool lays the path between the press and the release), and the cells that must carry the network afterwards. With `exact`, those are the ONLY cells of the network in the shape's area, each with exactly one piece.
struct Shape {
    name: &'static str,
    strokes: Vec<Vec<(i32, i32)>>,
    expect: Vec<(i32, i32)>,
    exact: bool,
    /// The last stroke redraws existing cells: it must change no piece (id, rotation) at all.
    redraw: bool,
    /// Straight runs (from, to) whose interior pieces must all share one piece id and rotation,
    /// and a horizontal run's rotation must differ from a vertical run's.
    runs: Vec<((i32, i32), (i32, i32))>,
}

fn line(a: (i32, i32), b: (i32, i32)) -> Vec<(i32, i32)> {
    let n = (b.0 - a.0).abs().max((b.1 - a.1).abs());
    (0..=n).map(|i| (a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n)).collect()
}

fn shapes() -> Vec<Shape> {
    let h = line((0, 0), (10, 0));
    let mut tee = line((0, 5), (10, 5));
    tee.extend(line((5, 0), (5, 4)));
    let mut cross = line((0, 5), (10, 5));
    cross.extend(line((5, 0), (5, 4)));
    cross.extend(line((5, 6), (5, 10)));
    let mut ell = line((0, 0), (10, 0));
    ell.extend(line((10, 1), (10, 10)));
    let mut ring = line((0, 0), (10, 0));
    ring.extend(line((10, 1), (10, 10)));
    ring.extend(line((0, 10), (9, 10)));
    ring.extend(line((0, 1), (0, 9)));
    vec![
        Shape {
            name: "straight",
            strokes: vec![vec![(0, 0), (10, 0)]],
            expect: h.clone(),
            exact: true,
            redraw: false,
            runs: vec![((1, 0), (9, 0))],
        },
        Shape {
            name: "diagonal",
            strokes: vec![vec![(0, 0), (8, 8)]],
            expect: vec![(0, 0), (8, 8)],
            exact: false,
            redraw: false,
            runs: vec![],
        },
        Shape {
            name: "corner",
            strokes: vec![vec![(0, 0), (10, 0)], vec![(10, 0), (10, 10)]],
            expect: ell,
            exact: true,
            redraw: false,
            runs: vec![((1, 0), (8, 0)), ((10, 2), (10, 9))],
        },
        Shape {
            name: "tee",
            strokes: vec![vec![(0, 5), (10, 5)], vec![(5, 5), (5, 0)]],
            expect: tee,
            exact: true,
            redraw: false,
            runs: vec![((1, 5), (3, 5)), ((5, 1), (5, 3))],
        },
        Shape {
            name: "cross",
            strokes: vec![vec![(0, 5), (10, 5)], vec![(5, 0), (5, 10)]],
            expect: cross,
            exact: true,
            redraw: false,
            runs: vec![((1, 5), (3, 5)), ((5, 7), (5, 9))],
        },
        Shape {
            name: "overlap redraw",
            strokes: vec![vec![(0, 0), (10, 0)], vec![(3, 0), (8, 0)]],
            expect: h,
            exact: true,
            redraw: true,
            runs: vec![((1, 0), (9, 0))],
        },
        Shape {
            name: "closed ring",
            strokes: vec![
                vec![(0, 0), (10, 0)],
                vec![(10, 0), (10, 10)],
                vec![(10, 10), (0, 10)],
                vec![(0, 10), (0, 0)],
            ],
            expect: ring,
            exact: true,
            redraw: false,
            runs: vec![((2, 0), (8, 0)), ((0, 2), (0, 8))],
        },
    ]
}

/// What the diagonal drag lays with the Street tool: a straight line on the start's column. Why:
/// in the original, NetworkTool sets the straight-only flag for Street, and with it
/// `BreakIntoStraightAndDiagSegments` does no diagonal snapping: when |dx| <= |dz| the end goes
/// onto the start's column.
fn street_diagonal() -> Shape {
    Shape {
        name: "diagonal",
        strokes: vec![vec![(0, 0), (8, 8)]],
        expect: line((0, 0), (0, 8)),
        exact: true,
        redraw: false,
        runs: vec![((0, 1), (0, 7))],
    }
}

/// The 3 x 3 grid of 11-cell areas of a 64 x 64 city: slot `i` is at (4 + 22 * (i % 3), 4 + 22 * (i / 3)).
fn anchor(i: usize) -> (i32, i32) {
    (4 + 22 * (i % 3) as i32, 4 + 22 * (i / 3) as i32)
}

fn abs(a: (i32, i32), p: (i32, i32)) -> (i32, i32) {
    (a.0 + p.0, a.1 + p.1)
}

/// Draws the shape with the network tool and checks what the player sees.
fn draw_shape(g: &Game, net: Net, a: (i32, i32), s: &Shape) -> Result<(), String> {
    let tool = original!(
        "cSC4ViewInputControlNetworkTool::OnMouseUpL",
        "the release of a drag commits the placement from the press cell to the release cell and the tool stays current"
    );
    let all: Vec<(i32, i32)> = s.strokes.iter().flatten().map(|p| abs(a, *p)).collect();
    let area = Area::around(&all, 1);
    g.show_cells(area.x1, area.z1, area.x2, area.z2)?;
    g.pick_net(net)?;
    let f0 = g.funds()?;
    g.ensure(
        g.net_cells_of(net, area)?.is_empty(),
        format!("{} {}: the area is not empty before drawing", net.name(), s.name),
    )?;
    let mut states = Vec::new();
    for stroke in &s.strokes {
        let cells = [abs(a, stroke[0]), abs(a, *stroke.last().expect("a stroke has cells"))];
        g.drag_cells(&cells)?;
        g.ensure(
            g.current_tool().as_deref() == Some(ids::tool::NETWORK),
            format!("{tool}: {} {}: the tool is {:?} after the drag", net.name(), s.name, g.current_tool()),
        )?;
        states.push(g.net_cells_of(net, area)?);
    }
    let placed = g.net_cells_of(net, area)?;
    let label = format!("{} {}", net.name(), s.name);
    // A two-cell-wide network (avenue, highways) turns and joins with its own multi-cell pieces
    // (the highway has no sharp corner piece), so for it only the straight runs and the single
    // stroke must sit exactly on the path; around joins its pieces stay within `width` cells.
    let wide_join = net.width() > 1 && s.strokes.len() > 1;
    // A wide network's lanes sit beside the dragged line on one side or the other (which side
    // depends on the drag's direction), so each straight run is looked for at the perpendicular
    // shift where it is whole.
    let run_cells = |from: (i32, i32), to: (i32, i32)| -> Vec<(i32, i32)> {
        let mut base = line(from, to);
        if net.width() == 1 {
            return base;
        }
        // Its turn and join pieces reach further along the run than a road's: the run's ends
        // (width cells each) are not held to the straight piece.
        let w = net.width() as usize;
        if base.len() > 2 * w + 1 {
            base = base[w..base.len() - w].to_vec();
        }
        let horizontal = from.1 == to.1;
        for k in [0, -1, 1, -2, 2] {
            let shifted: Vec<(i32, i32)> =
                base.iter().map(|&(x, z)| if horizontal { (x, z + k) } else { (x + k, z) }).collect();
            if shifted.iter().all(|c| placed.iter().any(|p| (p.x, p.z) == abs(a, *c))) {
                return shifted;
            }
        }
        base
    };
    let required: Vec<(i32, i32)> =
        if wide_join { s.runs.iter().flat_map(|&(f, t)| run_cells(f, t)).collect() } else { s.expect.clone() };
    for &(x, z) in &required {
        let c = abs(a, (x, z));
        let n = placed.iter().filter(|p| (p.x, p.z) == c).count();
        g.ensure(n >= 1, format!("{label}: no {} piece on cell {},{}", net.name(), c.0, c.1))?;
        g.ensure(n == 1, format!("{label}: {n} {} pieces on cell {},{}", net.name(), c.0, c.1))?;
    }
    if s.exact {
        // A two-cell-wide network also covers the cell before each path cell on the other axis.
        let w = net.width();
        let lo = if wide_join { -w } else { 0 };
        let want: std::collections::BTreeSet<(i32, i32)> = s
            .expect
            .iter()
            .flat_map(|p| (lo..w).flat_map(move |dx| (lo..w).map(move |dz| (p.0 - dx, p.1 - dz))))
            .map(|p| abs(a, p))
            .collect();
        let extra: Vec<(i32, i32)> = placed.iter().map(|p| (p.x, p.z)).filter(|c| !want.contains(c)).collect();
        g.ensure(extra.is_empty(), format!("{label}: pieces outside the drawn path on {extra:?}"))?;
    } else {
        // A diagonal stays on the band |dx - dz| <= 1 around its line (the diagonal pieces and
        // their staircase fillers).
        let off: Vec<(i32, i32)> =
            placed.iter().map(|p| (p.x - a.0, p.z - a.1)).filter(|(dx, dz)| (dx - dz).abs() > net.width()).collect();
        g.ensure(off.is_empty(), format!("{label}: pieces off the diagonal band at {off:?}"))?;
        g.ensure(placed.len() >= 9, format!("{label}: {} pieces for a 9-cell diagonal", placed.len()))?;
    }
    let mut run_rot = Vec::new();
    for &(from, to) in &s.runs {
        let cells: Vec<(i32, i32)> = run_cells(from, to).into_iter().map(|c| abs(a, c)).collect();
        let pcs: Vec<_> = cells.iter().filter_map(|c| placed.iter().find(|p| (p.x, p.z) == *c)).collect();
        g.ensure(pcs.len() == cells.len(), format!("{label}: the run {from:?}..{to:?} has holes"))?;
        let (piece, rot) = (pcs[0].piece, pcs[0].rotation);
        g.ensure(
            pcs.iter().all(|p| p.piece == piece && p.rotation == rot),
            format!(
                "{label}: the straight run {from:?}..{to:?} mixes pieces {:?}",
                pcs.iter().map(|p| (p.piece, p.rotation)).collect::<Vec<_>>()
            ),
        )?;
        run_rot.push((from.1 == to.1, piece, rot));
    }
    if let (Some(hz), Some(vt)) = (run_rot.iter().find(|r| r.0), run_rot.iter().find(|r| !r.0)) {
        g.ensure(
            hz.2 % 2 != vt.2 % 2,
            format!(
                "{label}: a horizontal and a vertical straight run share the rotation parity ({} vs {})",
                hz.2, vt.2
            ),
        )?;
    }
    if s.redraw {
        let (first, last) = (&states[0], &states[states.len() - 1]);
        g.ensure(first == last, format!("{label}: redrawing existing cells changed the pieces:\n{first:?}\n{last:?}"))?;
    }
    let f1 = g.funds()?;
    g.ensure(f1 < f0, format!("{label}: funds {f0} -> {f1}: placing a network must cost money"))?;
    g.cancel()?;
    g.ensure(
        g.current_tool().as_deref() != Some(ids::tool::NETWORK),
        format!("Esc left the network tool current after {}", s.name),
    )?;
    g.check_state()
}

/// A hill with the mayor's raise brush, then the network over its flank: some piece sits on a
/// slope (the four vertex heights differ).
fn draw_slope(g: &Game, net: Net, a: (i32, i32)) -> Result<(), String> {
    let centre = abs(a, (5, 5));
    g.show_cells(a.0, a.1, a.0 + 10, a.1 + 10)?;
    let h0 = g.altitude(centre.0, centre.1)?;
    g.pick_tool_button(Menu::Raise, ids::tool::TERRAIN)?;
    for _ in 0..12 {
        g.map_click(centre.0, centre.1, av_e2e::Btn::Left)?;
    }
    g.cancel()?;
    let h1 = g.altitude(centre.0, centre.1)?;
    g.ensure(h1 > h0, format!("the raise brush left the altitude at {h0} -> {h1}"))?;
    g.pick_net(net)?;
    g.drag_cells(&[abs(a, (0, 5)), abs(a, (10, 5))])?;
    let area = Area::around(&[abs(a, (0, 5)), abs(a, (10, 5))], 0);
    let placed = g.net_cells_of(net, area)?;
    g.ensure(placed.len() >= 8, format!("{}: {} pieces across the hill", net.name(), placed.len()))?;
    g.ensure(
        placed.iter().any(|p| p.slope),
        format!("{}: no piece on a slope across a hill raised to {h1} (from {h0}): {placed:?}", net.name()),
    )?;
    g.cancel()?;
    g.check_state()
}

/// Every network kind these tests draw is in the catalog of a new city: the transportation menus
/// of a new tile list them all (the catalog items of `ids::Net`). A missing or disabled item fails
/// (pitfall 3: it used to skip).
fn run_net(g: &mut Game, net: Net) -> Result<(), String> {
    g.enter_new_city()?;
    g.pick(net.menu(), net.item())?;
    g.cancel()?;
    let mut all = shapes();
    if net == Net::Street {
        for s in all.iter_mut().filter(|s| s.name == "diagonal") {
            *s = street_diagonal();
        }
    }
    for (i, s) in all.iter().enumerate() {
        // TODO(e2e): the turns and joins of the two-cell-wide networks (corner, tee, cross,
        // ring of avenue and highways) lay multi-cell transition pieces whose cells are not
        // known yet; they need a recording of the original (scenarios/diff, transport.lua) before
        // they are asserted. Their straight, diagonal and redraw shapes are.
        if net.width() > 1 && s.strokes.len() > 1 && !s.redraw {
            g.note(format!("{} {}: not asserted for a wide network (TODO above)", net.name(), s.name));
            continue;
        }
        draw_shape(g, net, anchor(i), s)?;
    }
    draw_slope(g, net, anchor(7))?;
    g.check_invariants()
}

macro_rules! network_test {
    ($(#[$m:meta])* $name:ident, $net:expr) => {
        e2e_test!(
            $(#[$m])*
            fn $name(g) {
                run_net(g, $net)
            }
        );
    };
}

network_test!(road_shapes, Net::Road);
network_test!(street_shapes, Net::Street);
network_test!(avenue_shapes, Net::Avenue);
network_test!(
    /// Bug B0453 (bugs/7b8a9ae4d4a6.json): the port panics in `GetTileInfoAtNeighborEdge` with edge 255 while the one-way shapes are drawn. Runs with `--ignored`.
    one_way_road_shapes,
    Net::OneWayRoad
);
network_test!(rail_shapes, Net::Rail);
network_test!(ground_highway_shapes, Net::GroundHighway);
network_test!(highway_shapes, Net::Highway);

e2e_test!(
    /// A road dragged across water makes a bridge. The water is made on the flat template: a canal dug 15 m below sea level fills a vertex under the sea level with water. The release opens the bridge dialog (when the tool has possible bridges); its OK button places. Then the canal cells carry bridge pieces, the banks road, and the funds dropped.
    fn road_over_water_builds_a_bridge(g) {
        let ui = original!("cSC4NetworkToolUI::OnMouseUpL", "a drag over water opens the bridge dialog 0x0c525b9e; OK (0x2000) places");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        let sea = g.city().terrain()?.sea_level;
        let (z, xa, xb) = (30, 26, 36);
        // Banks 3 m above the sea (the template's 30 m would be a cliff no road climbs), the
        // canal 5 m below it.
        g.setup().flatten(xa - 4, z - 10, xb + 4, z + 10, sea + 3.0)?;
        g.setup().flatten(xa + 2, z - 8, xb - 2, z + 8, sea - 5.0)?;
        for x in xa + 2..=xb - 2 {
            g.ensure(g.has_water(x, z)?, format!("the dug canal has no water at {x},{z}"))?;
        }
        g.ensure(!g.has_water(xa, z)? && !g.has_water(xb, z)?, "the banks are under water")?;
        g.pick(Menu::Roads, Net::Road.item())?;
        g.cancel()?;
        g.show_cells(xa - 1, z, xb + 1, z)?;
        g.pick_net(Net::Road)?;
        let f0 = g.funds()?;
        let before: std::collections::BTreeSet<u32> = g.windows().iter().map(|r| r.id).collect();
        // From flat land to flat land, as a player drags: the banks' edge cells xa+1 and xb-1 are
        // 8 m slopes half under water, and a drag that ends on the bank cell next to them fails
        // with the tool's "continue to drag across water and onto land on opposite shore" reason.
        g.drag_cells(&[(xa - 3, z), (xb + 3, z)])?;
        if !g.visible("0x0c525b9e") {
            let new: Vec<String> = g.windows().iter().filter(|r| !before.contains(&r.id)).map(|r| format!("0x{:08x} {}", r.id, r.kind)).collect();
            let placed = g.net_cells_of(Net::Road, Area::new(xa - 1, z, xb + 1, z))?;
            let alt: Vec<f32> = (xa..=xb).map(|x| g.city().altitude(x, z).unwrap_or(f32::NAN)).collect();
            return g.err(format!("{ui}: no bridge dialog after the drag over water; new windows {new:?}; pieces {placed:?}; altitudes {xa}..{xb} {alt:?} (sea {sea})"));
        }
        g.tap_path("0x0c525b9e/0x00002000")?;
        g.ensure(!g.visible("0x0c525b9e"), format!("{ui}: the bridge dialog stayed open after OK"))?;
        let placed = g.net_cells_of(Net::Road, Area::new(xa - 1, z, xb + 1, z))?;
        g.ensure(placed.iter().any(|p| p.bridge), format!("{ui}: no bridge piece between the banks {xa} and {xb} of row {z}: {placed:?}"))?;
        g.ensure(placed.iter().any(|p| p.x == xa) && placed.iter().any(|p| p.x == xb), format!("the banks carry no road: {placed:?}"))?;
        g.ensure(g.funds()? < f0, "the bridge cost nothing")?;
        g.cancel()?;
        g.check_invariants()
    }
);
