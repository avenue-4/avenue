//! Terrain edits on the flat empty tile: what raising and lowering a block of terrain does to the
//! altitudes the city reads back (cells, vertices, the whole-city sum) and what it leaves alone.
//! Terrain is edited with the setup command only as the step under test's precondition; the
//! readers are the game's own terrain map. Each test boots its own game and skips without game data.

use av_e2e::{Game, Template, e2e_test, original};

/// The block edited by the tests: cells 30..=34 in both axes (vertices 30..=35).
const BLOCK: (i32, i32, i32, i32) = (30, 30, 34, 34);

/// Loads the flat tile and returns its (flat) altitude. The tests compare heights exactly, which needs a whole
/// number of metres (the template sets the sea level plus 30): then every corner, half and quarter of a few metres
/// above or below it is exact in `f32`, whatever order the terrain adds them in.
fn flat(g: &Game) -> Result<f32, String> {
    g.load_template(Template::FlatEmpty)?;
    let base = g.altitude(10, 10)?;
    g.ensure(
        base.fract() == 0.0,
        format!("test precondition: the flat tile is at {base}, not a whole number of metres"),
    )?;
    Ok(base)
}

/// Whether two heights are the same `f32`.
fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

/// Sets the test block to `h` metres.
fn set_block(g: &Game, h: f32) -> Result<(), String> {
    g.setup().flatten(BLOCK.0, BLOCK.1, BLOCK.2, BLOCK.3, h)
}

e2e_test!(
    /// Behaviour: the flat template has no water and every cell at one height. Why: the base for
    /// every other terrain test; a terrain map reads back what was written to it.
    fn flat_template_is_dry_and_level(g) {
        let o = original!("cSTETerrain::GetAltitude", "the altitude of a flattened tile is one value everywhere and no vertex is below the sea");
        flat(g)?;
        let t = g.city().terrain()?;
        g.ensure(t.water_cells == 0, format!("{o}: {} water cells on a flat tile above the sea (sea {})", t.water_cells, t.sea_level))?;
        g.ensure(t.max_altitude - t.min_altitude < 0.5, format!("{o}: altitudes {} .. {}", t.min_altitude, t.max_altitude))?;
        g.ensure(t.min_altitude > t.sea_level, format!("{o}: lowest cell {} is not above the sea {}", t.min_altitude, t.sea_level))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: raising a block puts its inside cells at the new height. Why: a cell's height is
    /// the mean of its four corner vertices, and all four lie in the raised block.
    fn raised_block_reads_back_at_its_height(g) {
        let o = original!("cISTETerrainMap::GetAltitude", "the altitude at a cell centre interpolates the corner vertices, so a cell whose corners are all at h reads h");
        let base = flat(g)?;
        set_block(g, base + 12.0)?;
        for (x, z) in [(30, 30), (32, 32), (34, 34), (30, 34)] {
            let a = g.altitude(x, z)?;
            g.ensure(same(a, base + 12.0), format!("{o}: cell ({x}, {z}) reads {a}, expected {}", base + 12.0))?;
        }
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: cells away from an edit keep their height, bit for bit. Why: terraforming changes only the
    /// vertices of the edited rectangle, so a cell two cells from its edge cannot move at all.
    fn raising_a_block_leaves_far_cells_alone(g) {
        let o = original!("cISTETerrain::SetAltitudeRect", "only the vertices of the given rectangle change");
        let base = flat(g)?;
        let far = [(10, 10), (28, 32), (37, 32), (32, 28), (32, 37), (50, 50)];
        let mut before = Vec::new();
        for &(x, z) in &far {
            before.push(g.altitude(x, z)?);
        }
        set_block(g, base + 12.0)?;
        for (&(x, z), b) in far.iter().zip(before) {
            let a = g.altitude(x, z)?;
            g.ensure(same(a, b), format!("{o}: cell ({x}, {z}) moved {b} -> {a}"))?;
        }
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: the vertex readers agree with the cell readers: the corners of the raised block
    /// are at its height and the vertex just outside it is not. Why: a block of cells owns the
    /// vertices from its first corner to one past its last cell.
    fn vertices_of_a_raised_block_are_raised(g) {
        let o = original!("cISTETerrainMap::GetAltitudeAtVertex", "reads the height of one grid vertex; a rectangle of cells sets the vertices from its first corner to one past its last cell");
        let base = flat(g)?;
        set_block(g, base + 8.0)?;
        for (x, z) in [(30, 30), (35, 35), (30, 35), (35, 30)] {
            let a = g.city().vertex_altitude(x, z)?;
            g.ensure(same(a, base + 8.0), format!("{o}: vertex ({x}, {z}) reads {a}, expected {}", base + 8.0))?;
        }
        for (x, z) in [(29, 30), (36, 30), (30, 29), (30, 36), (20, 20)] {
            let a = g.city().vertex_altitude(x, z)?;
            g.ensure(same(a, base), format!("{o}: vertex ({x}, {z}) outside the block reads {a}, expected {base}"))?;
        }
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a cell on the slope between the raised block and the flat ground reads exactly halfway
    /// between the two. Why: two of its corners (one side) are raised and two are not, and the centre height
    /// interpolates the corners, so the centre is half the rise above the flat ground.
    fn slope_cell_lies_halfway_between_flat_and_raised(g) {
        let o = original!("cISTETerrainMap::GetAltitude", "the height at a cell centre interpolates its four corner vertices");
        let base = flat(g)?;
        set_block(g, base + 12.0)?;
        // Cell 29 touches vertex 30 (raised) and vertex 29 (not).
        let a = g.altitude(29, 32)?;
        g.ensure(same(a, base + 6.0), format!("{o}: slope cell reads {a}, expected {} (flat {base}, raised {})", base + 6.0, base + 12.0))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: raising a 5x5 block by 10 m grows the sum of the cell-centre heights by exactly 360.
    /// Why: the 25 cells inside move by the full rise (250); the 20 cells beside its sides have two raised corners
    /// and their centre moves half of it (100); of the four cells at its corners, which have one raised corner, the
    /// centres move 10 together (the centre lies on the cell's diagonal: the two whose diagonal ends at the raised
    /// corner move half the rise, the other two nothing; an average of the four corners gives a quarter each). All
    /// other cells stay.
    fn raising_adds_the_rise_to_the_height_sum(g) {
        let o = original!("cISTETerrain::SetAltitudeRect", "the vertices of the rectangle rise by the requested amount and the cells touching them follow");
        let base = flat(g)?;
        let s0 = g.city().terrain()?.altitude_sum;
        set_block(g, base + 10.0)?;
        let s1 = g.city().terrain()?.altitude_sum;
        g.note(format!("height sum {s0} -> {s1}"));
        g.ensure(s1 - s0 == 360.0, format!("{o}: the sum grew by {}, expected 360 (250 inside, 100 sides, 10 corners)", s1 - s0))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: lowering a 5x5 block by 10 m (still above the sea) shrinks the height sum by exactly 360 and
    /// puts the lowest cell exactly at the new height. Why: the mirror of raising; nothing floods above the sea.
    fn lowering_removes_height_and_stays_dry(g) {
        let o = original!("cISTETerrain::SetAltitudeRect", "lowering sets the rectangle's vertices lower; only vertices under the sea make water");
        let base = flat(g)?;
        let s0 = g.city().terrain()?.altitude_sum;
        set_block(g, base - 10.0)?;
        let t = g.city().terrain()?;
        g.ensure(s0 - t.altitude_sum == 360.0, format!("{o}: the sum went {s0} -> {}, expected 360 less", t.altitude_sum))?;
        g.ensure(same(t.min_altitude, base - 10.0), format!("{o}: the lowest cell is {}, expected {}", t.min_altitude, base - 10.0))?;
        g.ensure(t.water_cells == 0, format!("{o}: {} water cells with the block still {} m above the sea", t.water_cells, base - 10.0 - t.sea_level))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: raising a block and writing the old height back restores the exact terrain.
    /// Why: heights are only what was last written; no hidden state remains from the raise.
    fn raise_then_restore_gives_the_same_terrain(g) {
        let o = original!("cISTETerrain::SetAltitudeRect", "a rectangle set to a height holds that height regardless of what was there");
        let base = flat(g)?;
        let before = g.city().terrain()?;
        set_block(g, base + 15.0)?;
        set_block(g, base)?;
        let after = g.city().terrain()?;
        g.ensure(after.altitude_sum.to_bits() == before.altitude_sum.to_bits(), format!("{o}: sum {} -> {}", before.altitude_sum, after.altitude_sum))?;
        g.ensure(same(after.min_altitude, before.min_altitude) && same(after.max_altitude, before.max_altitude), format!("{o}: range {:?} -> {:?}", (before.min_altitude, before.max_altitude), (after.min_altitude, after.max_altitude)))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: terraforming does not move the sea. Why: the sea level is a property of the
    /// tile; only the vertices around it change, so water appears or goes by the land moving.
    fn terraforming_does_not_move_the_sea(g) {
        let o = original!("cISTETerrainMap::GetSeaLevel", "the sea level is the tile's own, whatever the land does");
        let base = flat(g)?;
        let s0 = g.city().terrain()?.sea_level;
        set_block(g, s0 - 6.0)?;
        set_block(g, base + 20.0)?;
        let s1 = g.city().terrain()?.sea_level;
        g.ensure(same(s1, s0), format!("{o}: sea level {s0} -> {s1}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a lot placed on raised flat ground stands there and leaves the ground at the
    /// height it was. Why: the ground under a lot on a plateau is already level, so building
    /// there has nothing to flatten.
    fn lot_on_a_plateau_keeps_the_ground_level(g) {
        let o = original!("cSC4LotManager::PlaceLot", "a lot placed on level ground is added and the terrain under it is not changed");
        let base = flat(g)?;
        g.setup().flatten(14, 14, 34, 34, base + 9.0)?;
        let h0 = g.altitude(20, 20)?;
        g.setup().place_lot(av_e2e::templates::lots::COAL_POWER, 16, 20, 0)?;
        let lots = g.lots(av_e2e::read::Area::new(10, 10, 30, 30))?;
        let h1 = g.altitude(20, 20)?;
        g.ensure(!lots.is_empty(), format!("{o}: no lot found after PlaceLot on the plateau"))?;
        g.ensure(same(h1, h0), format!("{o}: ground under the lot {h0} -> {h1}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a street dragged along raised level ground lays one piece per cell. Why: level
    /// ground is no obstacle to a network, whatever its height above the sea.
    fn street_on_a_plateau_is_continuous(g) {
        let o = original!("cSC4NetworkTool::PlaceNetwork", "a drag on level ground builds a piece in every cell of the path");
        let base = flat(g)?;
        g.setup().flatten(14, 20, 34, 24, base + 15.0)?;
        g.setup().place_network(av_e2e::Net::Street, 16, 22, 32, 22)?;
        let cells = g.net_cells_of(av_e2e::Net::Street, av_e2e::read::Area::new(16, 22, 32, 22))?;
        g.ensure(cells.len() == 17, format!("{o}: {} street pieces on a 17-cell path", cells.len()))?;
        g.check_state()
    }
);
