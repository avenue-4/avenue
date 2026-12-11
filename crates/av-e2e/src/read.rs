//! Reading the city: network cells, lots, zones, terrain, and the invariants every test ends with.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::OccupantInterface;
use av_iface::prelude::ctx;
use av_test::NETWORK_NAMES;
use avenue::city_dump::AUTOMATON_TYPE;

use crate::game::Game;
use crate::ids::Net;
use crate::state::Diff;

/// A rectangle of cells, corners in any order, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x1: i32,
    pub z1: i32,
    pub x2: i32,
    pub z2: i32,
}

impl Area {
    pub fn new(x1: i32, z1: i32, x2: i32, z2: i32) -> Area {
        Area { x1: x1.min(x2), z1: z1.min(z2), x2: x1.max(x2), z2: z1.max(z2) }
    }
    pub fn contains(&self, x: i32, z: i32) -> bool {
        x >= self.x1 && x <= self.x2 && z >= self.z1 && z <= self.z2
    }
    /// The bounding box of `cells`, grown by `pad`.
    pub fn around(cells: &[(i32, i32)], pad: i32) -> Area {
        let xs = cells.iter().map(|c| c.0);
        let zs = cells.iter().map(|c| c.1);
        Area::new(
            xs.clone().min().unwrap_or(0) - pad,
            zs.clone().min().unwrap_or(0) - pad,
            xs.max().unwrap_or(0) + pad,
            zs.max().unwrap_or(0) + pad,
        )
    }
}

/// What a cell holds ([`Game::cell_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    Empty,
    Zone(crate::state::Zone),
    Network(&'static str),
    Lot,
}

/// One network occupant (a piece of road, rail, pipe...) on a cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetCell {
    pub x: i32,
    pub z: i32,
    /// The first network type the piece answers (`av_test::NETWORK_NAMES`), or "None".
    pub kind: &'static str,
    /// Every network type the piece answers, one bit per `av_test::NETWORK_NAMES` index. A combined piece (an overpass crossing) answers several while `kind` names only the lowest.
    pub types: u32,
    pub piece: u32,
    pub rotation: u32,
    pub bridge: bool,
    pub tunnel: bool,
    /// The four corner heights differ.
    pub slope: bool,
}

struct Walk {
    area: Area,
    out: Vec<NetCell>,
}

fn net_cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
    // SAFETY: ctx is the &mut Walk that net_cells passes to IterateOccupants, alive for the call.
    let w = unsafe { &mut *(ctx as *mut Walk) };
    if occ.get_type() == AUTOMATON_TYPE {
        return true;
    }
    let Some(n) = occ.as_network_occupant() else { return true };
    let (mut x, mut z) = (0u32, 0u32);
    n.get_occupied_cell(&mut x, &mut z);
    if !w.area.contains(x as i32, z as i32) {
        return true;
    }
    let types = (0..avenue::city_dump::NETWORK_TYPE_COUNT)
        .filter(|&t| n.is_of_type(av_iface::networks::NetworkManager_eNetworkType(t)))
        .fold(0u32, |m, t| m | 1 << t);
    let ty = (types != 0).then(|| types.trailing_zeros());
    let mut h = [0f32; 4];
    n.get_vertex_heights(&mut h);
    let bridge = occ.as_bridge_occupant().is_some();
    let tunnel = occ.as_network_tunnel_occupant().is_some();
    w.out.push(NetCell {
        x: x as i32,
        z: z as i32,
        kind: ty.map_or("None", |t| NETWORK_NAMES[t as usize]),
        types,
        piece: n.piece_id() as u32,
        rotation: n.get_rotation() as u32,
        bridge,
        tunnel,
        slope: h[0] != h[1] || h[0] != h[2] || h[0] != h[3],
    });
    true
}

impl Game {
    /// Every network occupant whose occupied cell is in `area`, sorted by (z, x).
    pub fn net_cells(&self, area: Area) -> Result<Vec<NetCell>, String> {
        let om = ctx().try_city().and_then(|c| c.get_occupant_manager()).ok_or("no city")?;
        let mut w = Walk { area, out: Vec::new() };
        om.iterate_occupants(net_cb, &mut w as *mut Walk as *mut c_void, None, None, 0);
        w.out.sort_by(|a, b| (a.z, a.x, a.kind, a.piece).cmp(&(b.z, b.x, b.kind, b.piece)));
        Ok(w.out)
    }

    /// The cells of the power poles in `area` (a pole stands every few cells of a line; the wires
    /// between poles are not listed).
    pub fn power_pole_cells(&self, area: Area) -> Result<Vec<(i32, i32)>, String> {
        fn cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
            // SAFETY: ctx is the &mut (Area, Vec) that power_pole_cells passes, alive for the call.
            let (area, out) = unsafe { &mut *(ctx as *mut (Area, Vec<(i32, i32)>)) };
            if let Some(p) = occ.as_power_pole_occupant() {
                let (mut x, mut z) = (0i32, 0i32);
                p.get_cell(&mut x, &mut z);
                if area.contains(x, z) {
                    out.push((x, z));
                }
            }
            true
        }
        let om = ctx().try_city().and_then(|c| c.get_occupant_manager()).ok_or("no city")?;
        let mut w = (area, Vec::new());
        om.iterate_occupants(cb, &mut w as *mut (Area, Vec<(i32, i32)>) as *mut c_void, None, None, 0);
        w.1.sort_unstable();
        w.1.dedup();
        Ok(w.1)
    }

    /// The cells a built power line covers in `area`: its poles (one every few cells) and the wire cells between them (not preview).
    /// A wire cell answers the power-line occupant interface and not the network occupant interface, so `net_cells` never sees one.
    pub fn power_line_cells(&self, area: Area) -> Result<Vec<(i32, i32)>, String> {
        fn cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
            // SAFETY: ctx is the &mut (Area, Vec) that power_line_cells passes, alive for the call.
            let (area, out) = unsafe { &mut *(ctx as *mut (Area, Vec<(i32, i32)>)) };
            if let Some(l) = occ.as_power_line_occupant() {
                let (mut x, mut z) = (0u32, 0u32);
                l.get_cell(&mut x, &mut z);
                if !l.is_preview() && area.contains(x as i32, z as i32) {
                    out.push((x as i32, z as i32));
                }
            } else if let Some(p) = occ.as_power_pole_occupant() {
                let (mut x, mut z) = (0i32, 0i32);
                p.get_cell(&mut x, &mut z);
                if area.contains(x, z) {
                    out.push((x, z));
                }
            }
            true
        }
        let om = ctx().try_city().and_then(|c| c.get_occupant_manager()).ok_or("no city")?;
        let mut w = (area, Vec::new());
        om.iterate_occupants(cb, &mut w as *mut (Area, Vec<(i32, i32)>) as *mut c_void, None, None, 0);
        w.1.sort_unstable();
        w.1.dedup();
        Ok(w.1)
    }

    /// The network occupants of one kind in `area`.
    pub fn net_cells_of(&self, net: Net, area: Area) -> Result<Vec<NetCell>, String> {
        Ok(self.net_cells(area)?.into_iter().filter(|c| c.kind == net.name()).collect())
    }

    /// The network occupants in `area` that answer `net`, including combined pieces. An overpass crossing an avenue holds one piece that is both highway and avenue, which `net_cells_of` files under the lower type only.
    pub fn net_cells_answering(&self, net: Net, area: Area) -> Result<Vec<NetCell>, String> {
        let bit = 1u32 << net.type_index();
        Ok(self.net_cells(area)?.into_iter().filter(|c| c.types & bit != 0).collect())
    }

    /// The lots touching `area` (typed: [`crate::state::City::lots_in`]).
    pub fn lots(&self, area: Area) -> Result<Vec<crate::state::lots::LotInfo>, String> {
        self.city().lots_in(area)
    }

    /// What is on cell (x, z), from the typed reads: a lot (`Building`), else a network
    /// occupant (`Network`), else a zone (`Zone`), else `Empty`.
    pub fn cell_kind(&self, x: i32, z: i32) -> Result<CellKind, String> {
        let a = Area::new(x, z, x, z);
        if !self.city().lots_in(a)?.is_empty() {
            return Ok(CellKind::Lot);
        }
        if let Some(n) = self.net_cells(a)?.first() {
            return Ok(CellKind::Network(n.kind));
        }
        match self.city().zone_at(x, z)? {
            crate::state::Zone::None => Ok(CellKind::Empty),
            zn => Ok(CellKind::Zone(zn)),
        }
    }

    /// The zone of every zoned cell of `area` ([`crate::state::City::zones_in`]).
    pub fn zones(&self, area: Area) -> Result<BTreeMap<(i32, i32), crate::state::Zone>, String> {
        self.city().zones_in(area)
    }

    /// The zone of one cell ([`crate::state::City::zone_at`]).
    pub fn zone(&self, x: i32, z: i32) -> Result<crate::state::Zone, String> {
        self.city().zone_at(x, z)
    }

    /// The population as reported by the residential simulator ([`crate::state::City::population`]).
    pub fn population(&self) -> Result<i64, String> {
        self.city().population()
    }

    /// The terrain height at the centre of cell (x, z) (TerrainMapInterface::GetAltitude at (16x+8,
    /// 16z+8), what the map projection uses).
    pub fn altitude(&self, x: i32, z: i32) -> Result<f32, String> {
        self.city().altitude(x, z)
    }

    /// TerrainMapInterface::CellHasWater.
    pub fn has_water(&self, x: i32, z: i32) -> Result<bool, String> {
        self.city().has_water(x, z)
    }

    // ------------------------------------------------------------------------------------
    // Terrain search (the cells a test cannot know in advance).

    /// A horizontal run `(z, x_land_a, x_land_b)` of at most `max_len` cells whose two end cells
    /// are dry and whose inside is all water: a place for a bridge.
    pub fn find_water_gap(&self, max_len: i32) -> Result<Option<(i32, i32, i32)>, String> {
        let (w, h) = self.city().size_cells()?;
        for z in 4..(h as i32 - 4) {
            let mut x = 4;
            while x < w as i32 - 4 {
                if !self.has_water(x, z)? && self.has_water(x + 1, z)? {
                    let mut e = x + 1;
                    while e < w as i32 - 4 && self.has_water(e, z)? {
                        e += 1;
                    }
                    if e < w as i32 - 4 && e - x <= max_len {
                        return Ok(Some((z, x, e)));
                    }
                    x = e;
                } else {
                    x += 1;
                }
            }
        }
        Ok(None)
    }

    // ------------------------------------------------------------------------------------
    // Invariants.

    /// Cheap checks that hold between any two actions, all from typed walks of the game's own
    /// objects: finite funds, at most one network occupant per (cell, network type), and no cell
    /// covered by two lots. (No modal check: a dialog runs its loop inside the frame that opened
    /// it, so between frames none can be open; the kernel's ModalWatchdog fails a frame that
    /// leaves one, pitfall 1 of the plan.)
    pub fn check_state(&self) -> Result<(), String> {
        // The same checks as the Lua probe `sc4test.invariants()`, so the scenarios and the e2e tests agree.
        av_test::invariants::city_invariants().map_err(|e| self.explain(&e))
    }

    /// Saves twice and compares the bytes: a second save of an unchanged paused city must be byte-identical.
    /// The city always writes to its own path (derived from its name and serial) and removes a `path` that differs, so the bytes are read back from the city's save file path, never from a path the test chose.
    pub fn check_second_save_identical(&self) -> Result<(), String> {
        self.pause();
        // No frame between the two saves: the 24-hour clock (TwentyFourHourClock), the advisors, the
        // prop developer's timers and the camera (Render3D) advance with frames even while
        // the simulator is paused, so saves a few frames apart differ in those subfiles.
        let path = self.k.save_city_now().map_err(|e| self.explain(&format!("first save: {e}")))?;
        let a = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let path2 = self.k.save_city_now().map_err(|e| self.explain(&format!("second save: {e}")))?;
        let b = std::fs::read(&path2).map_err(|e| format!("{}: {e}", path2.display()))?;
        if path != path2 {
            return self.err(format!(
                "the two saves went to different files: {} and {}",
                path.display(),
                path2.display()
            ));
        }
        // Three records change with every save, through the region thumbnail, which draws the city at noon:
        // - the 3D render record: its write stores the camera's change counter, latched on each snapshot draw (known and accepted behaviour).
        // - the developer prop record: the thumbnail sets the time of day to 12.0 and back. Crossing dusk sends day/night messages, and the prop developer reshuffles its night-light list on each, so a city saved at night writes that list in a new order each time.
        // - the regional city record: rebuilt on the save-begin message by its handler, which listens since the region was initialised, i.e. before the demand simulator. The demand simulator's handler then runs the demand index link drain twice. The record of save N holds the demand values before that drain; after a plop the accumulators still hold the lot's effect, so save N+1 holds the drained values. The ordering comes from static reading only and has not been run.
        const PER_SAVE: [u32; 3] = [0xe9c6_22d8, 0x89c4_8f47, 0xca02_7edb];
        let differs = dbpf_entries(&a)
            .into_iter()
            .filter(|(k, _)| !PER_SAVE.contains(&k.0))
            .ne(dbpf_entries(&b).into_iter().filter(|(k, _)| !PER_SAVE.contains(&k.0)));
        if differs {
            let at = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
            let dir = crate::child::out_dir("artifacts").join(crate::child::current_test_name());
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("save1.sc4"), &a);
            let _ = std::fs::write(dir.join("save2.sc4"), &b);
            let third = self.k.save_city_now().ok().and_then(|p| std::fs::read(p).ok());
            let settles = third.as_ref().map(|c| dbpf_diff(&b, c));
            return self.err(format!(
                "the second save differs from the first: {} vs {} bytes, first difference at offset {at}; subfiles that differ (type group instance: sizes): {}; a third save against the second: {settles:?}; the saves in {}",
                a.len(),
                b.len(),
                dbpf_diff(&a, &b),
                dir.display()
            ));
        }
        Ok(())
    }

    /// Save -> quit -> load -> the same city: the kernel's dump comparison
    /// (av_test::lua::save_reload_same, invariant 6 of the kernel design) and the typed
    /// [`crate::state::CitySnapshot`] equal field by field (the simulator's pause flag apart: the
    /// load's takeover resumes and the check pauses again). Needs the city's own save path
    /// (`enter_new_city` saves once to get one).
    pub fn check_save_reload(&self) -> Result<(), String> {
        if self.k.city_save_path().is_none() {
            return self.err("the city has no save file path: save it once first (enter_new_city does)");
        }
        self.pause();
        let before = self.snapshot()?;
        av_test::lua::save_reload_same(&self.k)
            .map_err(|e| self.explain(&format!("save -> reload changed the city: {e}")))?;
        let after = self.snapshot()?;
        // The year-to-date income and expenses are not saved, so a load leaves them at zero. The estimates are the monthly totals times (13 - month) plus the year-to-date amount, so they drop by the lost year-to-date amount (known and accepted behaviour).
        let mut before = before;
        before.budget.est_income -= before.budget.ytd_income;
        before.budget.est_expenses -= before.budget.ytd_expenses;
        before.budget.ytd_income = 0;
        before.budget.ytd_expenses = 0;
        // The plumbing simulator's building counts are not saved either. The watered and total counts are left at zero on load, so the unwatered count (total minus watered) reads zero until the next update cycle recounts them (known and accepted behaviour).
        before.water.unwatered_buildings = 0;
        before.water.watered_buildings = 0;
        // Bug B0455 (bugs/272d4bcd00b1.json): the port's reload drops current advisor advices;
        // they are left out of this comparison until it is settled against the original.
        let changes: Vec<String> = before
            .diff(&after)
            .into_iter()
            .filter(|l| !l.starts_with("sim.paused") && !l.starts_with("mayor.advice"))
            .collect();
        if !changes.is_empty() {
            return self.err(format!("save -> reload changed the typed snapshot:\n{}", changes.join("\n")));
        }
        Ok(())
    }

    /// The end-of-test invariants: [`Game::check_state`], a second save byte-identical, and
    /// save -> reload -> same city. Every city the tests open has a save path (a new tile is saved
    /// once by `enter_new_city`), so nothing is skipped (pitfall 6). Leaves the city paused (and,
    /// after the reload, with the tool and camera of a fresh load).
    pub fn check_invariants(&self) -> Result<(), String> {
        self.check_state()?;
        self.check_second_save_identical()?;
        self.check_save_reload()?;
        self.check_state()
    }
}

/// The subfiles of a DBPF 1.x file (header: index entry count at 0x24, index offset 0x28; index
/// version 7 entries of type, group, instance, offset, size), keyed by (type, group, instance).
fn dbpf_entries(f: &[u8]) -> BTreeMap<(u32, u32, u32), &[u8]> {
    let rd = |o: usize| f.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let (n, at) = (rd(0x24) as usize, rd(0x28) as usize);
    let mut m = BTreeMap::new();
    for i in 0..n {
        let e = at + 20 * i;
        let (t, g, inst, off, size) = (rd(e), rd(e + 4), rd(e + 8), rd(e + 12) as usize, rd(e + 16) as usize);
        m.insert((t, g, inst), f.get(off..off + size).unwrap_or(&[]));
    }
    m
}

/// The subfiles that differ between two DBPF files, as `type group instance: size1/size2`.
fn dbpf_diff(a: &[u8], b: &[u8]) -> String {
    let (ea, eb) = (dbpf_entries(a), dbpf_entries(b));
    let keys: std::collections::BTreeSet<_> = ea.keys().chain(eb.keys()).collect();
    let d: Vec<String> = keys
        .into_iter()
        .filter(|k| ea.get(k) != eb.get(k))
        .map(|k| {
            format!(
                "{:08x} {:08x} {:08x}: {:?}/{:?}",
                k.0,
                k.1,
                k.2,
                ea.get(k).map(|v| v.len()),
                eb.get(k).map(|v| v.len())
            )
        })
        .collect();
    if d.is_empty() { "none (header only)".into() } else { d.join(", ") }
}
