//! `g.setup()`: the only setters of the e2e tests. A precondition that the test does not exercise
//! (money to build with, an ordinance already on, a flat map...) is put here through the game's
//! own interfaces or commands; the behaviour under test is then driven through the UI and checked
//! with the reads of [`crate::state`]. Every setter cites the original's method it calls.

use crate::Game;

/// Borrowed from `Game::setup()`.
pub struct Setup<'g> {
    pub g: &'g Game,
}

impl Setup<'_> {
    /// Runs one game command line through the cheat box entry point; returns an error unless the command's status is 0.
    pub fn command(&self, line: &str) -> Result<(), String> {
        let r = self.g.k.exec(line);
        self.g.note(format!("setup: {line} -> {}", r.status));
        if r.status != 0 {
            return self.g.err(format!("`{line}`: status {}", r.status));
        }
        self.g.frames(2);
        Ok(())
    }

    /// `PlaceNetwork <type> x1 z1 x2 z2 false`: lays the network from cell (x1, z1) to (x2, z2), as the tool does for a drag between them.
    pub fn place_network(&self, net: crate::Net, x1: i32, z1: i32, x2: i32, z2: i32) -> Result<(), String> {
        self.command(&format!("PlaceNetwork {} {x1} {z1} {x2} {z2} false", net.name()))
    }

    /// `PlaceZone <zone> x1 z1 x2 z2`; `Zone::None` dezones.
    pub fn place_zone(&self, zone: super::Zone, x1: i32, z1: i32, x2: i32, z2: i32) -> Result<(), String> {
        self.command(&format!("PlaceZone {} {x1} {z1} {x2} {z2}", zone.raw()))
    }

    /// `PlaceLot <lot configuration id> x z <facing> false false` (facing 0 N .. 3 W).
    /// A facing-0 4x4 lot at (x, z) covers x+1..x+4 by z-2..z+1.
    pub fn place_lot(&self, lot_id: u32, x: i32, z: i32, facing: u32) -> Result<(), String> {
        self.command(&format!("PlaceLot {lot_id} {x} {z} {facing} false false"))
    }

    /// `Demolish x1 z1 x2 z2 None` (the app command the Lua scenarios use, scenarios/lua/play.lua
    /// step_demolish): bulldozes everything in the rectangle.
    pub fn demolish(&self, x1: i32, z1: i32, x2: i32, z2: i32) -> Result<(), String> {
        self.command(&format!("Demolish {x1} {z1} {x2} {z2} \"None\""))
    }

    /// Sets every terrain vertex of the cell rectangle (its corner vertices included) to `height` metres, with redisplay so the water level is recomputed. Locked vertices (flag 0x4000) stay.
    pub fn flatten(&self, x1: i32, z1: i32, x2: i32, z2: i32, height: f32) -> Result<(), String> {
        let t = self.g.city().get("terrain", |c| c.get_terrain())?;
        let mut r = av_iface::GridRect { x1: x1.min(x2), y1: z1.min(z2), x2: x1.max(x2) + 1, y2: z1.max(z2) + 1 };
        t.set_altitude_rect(&mut r, height, true, 0);
        self.g.frames(2);
        Ok(())
    }
}
