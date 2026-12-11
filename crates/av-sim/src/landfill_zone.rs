//! `GarbageHeap` is a plain object with no COM interface. Its methods take `&mut self`.

use crate::landfill_developer::{
    landfill_decay_rate, max_garbage_to_decay_per_month_per_zone, max_garbage_to_take_per_month_per_tile,
};
use av_iface::msg::{self, MessageId};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use av_iface::*;

/// Both truck object names are compile-time constants, so nothing has to run at startup to build them.
/// Shared header constants are kept once for the whole port.
pub const GARBAGE_TRUCK_GENERATOR_NAME: &str = "garbage_out";
/// Object name of the garbage truck attractor: `garbage_attract`.
pub const GARBAGE_TRUCK_ATTRACTOR_NAME: &str = "garbage_attract";

/// 1.5 * 2^23: adding this to a float rounds the float to the nearest integer.
const ROUND_MAGIC: f32 = 12_582_912.0;

/// `GarbageHeap` needs no cleanup beyond dropping its fields, so it has no `Drop` impl.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct GarbageHeap {
    pub x: u32,
    pub z: u32,
    /// Written as a 16-bit value, read back as set when it equals 1.
    pub valid: bool,
    /// Same encoding as the flag above: a 16-bit value, read back as set when it equals 1.
    pub full: bool,
    pub capacity: u32,
    /// The amount of garbage still in the heap; `DecayGarbage` takes from it.
    pub garbage: u32,
}

impl GarbageHeap {
    /// Writes version 2 as a u16, then the heap's fields in a fixed order. The two flags are written as u16 values, and the field at offset 0x1c is written before the one at 0x18. Always returns true.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        s.set_uint32(self.x);
        s.set_uint32(self.z);
        s.set_uint16(u16::from(self.valid));
        s.set_uint16(u16::from(self.full));
        s.set_uint32(self.garbage);
        s.set_uint32(self.capacity);
        true
    }

    /// Reads the version, which must be 2. Otherwise returns false without reading anything else.
    /// Then reads the fields in the same order as `write`, setting each flag when its value is 1.
    /// The u16 used for the flags starts at 0 here. It only matters if the stream fails before writing it.
    pub fn read(&mut self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        s.get_uint32(&mut self.x);
        s.get_uint32(&mut self.z);
        let mut flag = 0u16;
        s.get_uint16(&mut flag);
        self.valid = flag == 1;
        s.get_uint16(&mut flag);
        self.full = flag == 1;
        s.get_uint32(&mut self.garbage);
        s.get_uint32(&mut self.capacity);
        true
    }

    /// If garbage remains, computes the monthly decay as the garbage count times the decay rate, rounded to the nearest integer.
    /// The result is at least 1, at most the per-zone monthly maximum (compared as unsigned), and never more than the garbage left.
    /// The rate and the maximum are the landfill developer's tuned values.
    /// Deducts that amount from the stored garbage and returns it.
    pub fn decay_garbage(&mut self) -> u32 {
        let left = self.garbage;
        if left == 0 {
            return 0;
        }
        // cvtsi2ss of the zero-extended u32 (64-bit form): exact value, rounded once.
        let scaled = left.to_f32_lossy() * landfill_decay_rate() + ROUND_MAGIC;
        let rounded = scaled.to_bits().wrapping_add(0xb4c0_0000);
        let amount = if rounded == 0 { 1 } else { rounded.min(max_garbage_to_decay_per_month_per_zone()) };
        let taken = left.min(amount);
        self.garbage = left - taken;
        taken
    }
}

// ---------------------------------------------------------------- LandfillZone (R-O0-04a)

use std::cell::RefCell;
use std::rc::Rc;

/// Interface ID that the landfill zone accepts in addition to the base unknown interface.
pub const IID_LANDFILL_ZONE: u32 = 0x452294aa;
/// Occupant type identifying landfill occupants.
const OCCUPANT_TYPE_LANDFILL: u32 = crate::landfill_occupant::OCCUPANT_TYPE_LANDFILL;
/// Occupant type identifying lot base texture occupants.
const OCCUPANT_TYPE_LOT_BASE_TEXTURE: u32 = 0x497f_6d9d;
/// Prop type of the 'not connected' zot prop placed on the zone.
const ZOT_PROP_TYPE: u32 = 0x107a_0000;
/// Name of the script for the seagulls effect.
pub const SEAGULLS_EFFECTS_SCRIPT: &str = "flock_of_seagulls";
/// Developer types used by the zone's connection check. There are 12 entries.
pub const DEVELOPER_TYPES: [u32; 12] =
    [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4200, 0x4300, 0x4100, 0x4400];
/// Texture id of the full landfill tile, whose rotation is random (0x2fa0000).
const RANDOM_ROTATION_TILE: i32 = 49_938_432;

/// Sets the default landfill tile cost stored in the thread-local above.
pub fn set_default_landfill_tile_cost(v: u64) {
    THREAD_STATE.with(|tls| tls.landfill_zone_k_default_landfill_tile_cost.set(v));
}

/// Looks up a mask in the tile rules table and returns its (texture id, rotation).
/// When the texture id is 0x2fa0000, the entry first gets a new rotation of (`rand()` % 4) << 1, using C-style remainder.
fn tile_rule(mask: u32) -> (i32, i32) {
    THREAD_STATE.with(|tls| {
        let t = &tls.landfill_tile_rules;
        let mut t = t.borrow_mut();
        let i = mask as usize * 3 + 1;
        if t[i] == RANDOM_ROTATION_TILE {
            let r = framework::libc_rand::rand();
            t[i + 1] = (r % 4) << 1;
        }
        (t[i], t[i + 1])
    })
}

/// sLandfillTileRules entry 0's texture id (the `.f4` `CreateLandfillOccupant` compares with).
fn empty_tile_id() -> i32 {
    THREAD_STATE.with(|tls| tls.landfill_tile_rules.borrow()[1])
}

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_i64;
use framework::cast::*;

/// Creates the lot base texture occupant for the cell. The port has no class registry, so the class object is always a new lot base texture occupant from av_lib. This is the same object that `create_lot_base_texture_occupant` in `lot_developer.rs` returns, and the Rc holds the reference.
fn new_lot_base_texture_occupant() -> Rc<dyn LotBaseTextureOccupantInterface> {
    ::av_lib::lot_base_texture_occupant::LotBaseTextureOccupant::new() as Rc<dyn LotBaseTextureOccupantInterface>
}

/// The base texture of an empty landfill cell (x, z): texture `0x1005`, white, with the zone display alpha `alpha`.
/// The cell is one of the zone's, inside the city, so it fits in 16 bits.
fn empty_cell_texture_spec(x: i32, z: i32, alpha: u8) -> LotBaseTextureOccupant_LotBaseTextureSpecification {
    LotBaseTextureOccupant_LotBaseTextureSpecification {
        texture_id: 0x1005,
        field_48: [0xff, 0xff, 0xff, alpha],
        field_4c: [1, 0],
        ..Default::default()
    }
    .at_cell(x.trunc::<u16>(), z.trunc::<u16>())
}

/// Plain object owned by the landfill developer's list. Methods take `&mut self`, and the reference count exists only for `add_ref` and `release`.
#[derive(Default)]
pub struct LandfillZone {
    pub ref_count: u32,
    /// Whether the zone has been initialized.
    pub initialized: bool,
    /// The zone's cells, allocated with `new` in the constructor and in Read, freed by Shutdown.
    pub region: Option<Box<CellRegion<i32>>>,
    /// Heap count: `heaps_x` times `heaps_z`.
    pub heap_count: i32,
    /// Number of heaps along the z axis.
    pub heaps_z: i32,
    /// Number of heaps along the x axis.
    pub heaps_x: i32,
    pub heaps: Vec<GarbageHeap>,
    pub completely_dezoned: u8,
    /// Whether the zone is connected to a road with garbage producers (`UpdateZone`).
    pub connected: bool,
    /// Cached number of cells.
    pub cell_count: i32,
    /// Whether the cached cell count needs recalculating.
    pub cell_count_dirty: bool,
    pub capacity: u32,
    /// Levelled altitude.
    pub level_altitude: f32,
    pub road_cell: GridPoint<i32>,
    /// The "not connected" zot prop.
    pub zot: Option<Rc<dyn OccupantInterface>>,
    pub truck_generator: Option<Rc<dyn AutomataControllerInterface>>,
    pub truck_attractor: Option<Rc<dyn AutomataControllerInterface>>,
    pub seagulls: Option<Rc<dyn VisualEffectInterface>>,
    pub automata: Option<Rc<dyn AutomataControllerManagerInterface>>,
    pub effects: Option<Rc<dyn EffectsManagerInterface>>,
    pub city: Option<Rc<dyn CityInterface>>,
    pub terrain: Option<Rc<dyn TerrainInterface>>,
    pub pollution: Option<Rc<dyn PollutionSimulatorInterface>>,
    pub occupants: Option<Rc<dyn OccupantManagerInterface>>,
    pub zone_manager: Option<Rc<dyn ZoneManagerInterface>>,
}

/// A zone as LandfillDeveloper's list holds it (`Rc<ZoneCell>`, `landfill_developer.rs)`: the
/// zone in a `RefCell` (its methods take `&mut self`), wrapped so the face the other crates hold
/// (`av_iface::LandfillZone`) can be implemented on it. Derefs to the `RefCell`.
pub struct ZoneCell(pub RefCell<LandfillZone>);

impl ZoneCell {
    pub fn new(z: LandfillZone) -> Self {
        Self(RefCell::new(z))
    }
}

impl std::ops::Deref for ZoneCell {
    type Target = RefCell<LandfillZone>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Implements the interface with a shared borrow of the zone. Callers that set the situation target run outside the zone's own `&mut self` methods, so the borrow never overlaps one.
impl av_iface::LandfillZoneInterface for ZoneCell {
    /// Returns the region's bounds, or None when there is no region.
    fn region_bounds(&self) -> Option<GridRect<i32>> {
        self.0.borrow().region.as_deref().map(|r| r.bounds)
    }
}

/// Index of heap (x, z) when `0 <= x < heaps_x` and `0 <= z < heaps_z` (signed compares, as the
/// inline tests of `UpdateSurroundingTiles` / `InvalidateSurroundingHeaps`).
fn heap_index(zone: &LandfillZone, x: i32, z: i32) -> Option<usize> {
    (x >= 0 && z >= 0 && zone.heaps_x > x && zone.heaps_z > z)
        .then(|| z.wrapping_mul(zone.heaps_x).wrapping_add(x).wrap::<usize>())
}

impl LandfillZone {
    /// Creates an empty zone with all fields zeroed and the cell count marked dirty.
    pub fn new() -> Self {
        Self { cell_count_dirty: true, ..Default::default() }
    }

    /// Creates a zone from a region. It copies the region's rectangle and cell map, sets `heaps_x` = x2 - x1 and `heaps_z` = y2 - y1, and creates one empty, valid heap per (x, z) cell, with z as the outer loop.
    pub fn new_with_region(r: &CellRegion<i32>) -> Self {
        let mut z = Self::new();
        let region = Box::new(r.clone());
        z.heaps_x = region.bounds.x2.wrapping_sub(region.bounds.x1);
        z.heaps_z = region.bounds.y2.wrapping_sub(region.bounds.y1);
        z.heap_count = z.heaps_z.wrapping_mul(z.heaps_x);
        z.region = Some(region);
        z.heaps.clear();
        if z.heap_count > 0 {
            for hz in 0..z.heaps_z {
                for hx in 0..z.heaps_x {
                    z.heaps.push(GarbageHeap {
                        x: hx.cast_unsigned(),
                        z: hz.cast_unsigned(),
                        valid: true,
                        ..Default::default()
                    });
                }
            }
        }
        z
    }

    fn reg(&self) -> &CellRegion<i32> {
        self.region.as_deref().expect("cSC4LandfillZone +0x10")
    }

    /// Increments the reference count and returns it.
    pub fn add_ref(&mut self) -> u32 {
        self.ref_count = self.ref_count.wrapping_add(1);
        self.ref_count
    }

    /// If the count is 2 or more, decrements it and returns the new count.
    /// Otherwise shuts the zone down, deletes it and returns 0. The delete drops the owner's last reference, since the developer's list has already removed the zone, so the count is left at 0.
    pub fn release(&mut self) -> u32 {
        if self.ref_count >= 2 {
            self.ref_count -= 1;
            return self.ref_count;
        }
        self.shutdown();
        self.ref_count = 0;
        0
    }

    /// Accepts the base unknown interface and the landfill zone interface (`IID_SC4_LANDFILL_ZONE`). For either, returns this with the reference count incremented.
    pub fn query_interface(&mut self, iid: u32) -> bool {
        if iid == 1 || iid == IID_LANDFILL_ZONE {
            self.add_ref();
            return true;
        }
        false
    }

    /// Always returns true.
    pub fn do_message(&mut self) -> bool {
        true
    }

    /// Releases the zot and frees the heap list. Dropping the fields already does this, so no explicit `Drop` is needed.
    pub fn destroy(&mut self) {
        self.zot = None;
        self.heaps = Vec::new();
    }

    /// Searches the cells one step outside the region's rectangle, clamped to the city. The order is top row, bottom row, left column, right column.
    /// At each cell it asks the traffic network whether there is a road (`0x1f4f`).
    /// Returns the first road cell found, or `None` when no neighbouring cell has a road.
    pub fn first_road_tile_neighbor(&self) -> Option<GridPoint<i32>> {
        let city = self.city.as_ref().expect("cSC4LandfillZone +0x90");
        let max_x = city.cell_count_x().wrapping_sub(1);
        let max_z = city.cell_count_z().wrapping_sub(1);
        let b = self.reg().bounds;
        let x1 = if b.x1 <= 0 { 0 } else { b.x1 - 1 };
        let x2 = if b.x2 >= max_x { max_x } else { b.x2 + 1 };
        let z2 = if b.y2 >= max_z { max_z } else { b.y2 + 1 };
        let z1 = if b.y1 <= 0 { 0 } else { b.y1 - 1 };
        let road = |x: i32, z: i32| {
            let net = ctx().city().get_traffic_network();
            net.expect("GetTrafficNetwork").find_network_occupant_of_type(x, z, 8015, true).is_some()
        };
        if b.y1 > 0 {
            for x in x1..x2 {
                if road(x, z1) {
                    return Some(GridPoint { x, y: z1 });
                }
            }
        }
        if self.reg().bounds.y2 < z2 {
            for x in x1..x2 {
                if road(x, z2) {
                    return Some(GridPoint { x, y: z2 });
                }
            }
        }
        if self.reg().bounds.x1 > x1 {
            for z in z1..z2 {
                if road(x1, z) {
                    return Some(GridPoint { x: x1, y: z });
                }
            }
        }
        if self.reg().bounds.x2 < x2 {
            for z in z1..z2 {
                if road(x2, z) {
                    return Some(GridPoint { x: x2, y: z });
                }
            }
        }
        None
    }

    /// Places the garbage truck generator (`garbage_out`, flags 8 and 0x100) and the attractor (`garbage_attract`, flag 8) at the road neighbour, at terrain height.
    /// Then starts the seagulls effect at the region's centre, 64 units above the terrain.
    pub fn init_zone_effects(&mut self) {
        let p = self.first_road_tile_neighbor().unwrap_or_else(|| {
            let b = self.reg().bounds;
            GridPoint { x: b.x1, y: b.y1 }
        });
        self.road_cell = p;
        let city = self.city.clone().expect("cSC4LandfillZone +0x90");
        let terrain = self.terrain.clone().expect("cSC4LandfillZone +0x98");
        let (mut x, mut z) = (0.0f32, 0.0f32);
        city.cell_center_to_position(p.x, p.y, &mut x, &mut z);
        let pos = [x, terrain.get_altitude(x, z), z];
        if let Some(acm) = self.automata.clone() {
            if self.truck_generator.is_none() {
                self.truck_generator = acm.add_controller_from_template_name(
                    None,
                    &EngineString::from(GARBAGE_TRUCK_GENERATOR_NAME),
                    Some(&pos),
                );
                if let Some(g) = &self.truck_generator {
                    g.set_flag(AutomataControllerControllerFlag(8), true);
                    g.set_flag(AutomataControllerControllerFlag(256), true);
                }
            }
            if self.truck_attractor.is_none() {
                self.truck_attractor = acm.add_controller_from_template_name(
                    None,
                    &EngineString::from(GARBAGE_TRUCK_ATTRACTOR_NAME),
                    Some(&pos),
                );
                if let Some(a) = &self.truck_attractor {
                    a.set_flag(AutomataControllerControllerFlag(8), true);
                }
            }
        }
        if self.seagulls.is_some() {
            return;
        }
        let Some(em) = self.effects.clone() else { return };
        let mut fx = None;
        if !em.create_visual_effect_by_name(SEAGULLS_EFFECTS_SCRIPT, &mut fx) {
            return;
        }
        self.seagulls = fx;
        let b = self.reg().bounds;
        let (mut x, mut z) = (0.0f32, 0.0f32);
        city.cell_center_to_position(i32::midpoint(b.x2, b.x1), i32::midpoint(b.y2, b.y1), &mut x, &mut z);
        let y = terrain.get_altitude(x, z) + 64.0f32;
        let mut t = Transform { generation: 1, flags: 1, ..Default::default() };
        t.rot.rows[0].x = 1.0;
        t.rot.rows[1].y = 1.0;
        t.rot.rows[2].z = 1.0;
        t.trans_scale = [x, y, z, 1.0];
        let fx = self.seagulls.as_ref().expect("seagulls");
        fx.set_source_transform(&t);
        fx.start(VisualEffectTransitionType(0));
    }

    /// Runs once. Acquires the services it needs: city, occupant manager, terrain, pollution and effects. The automata controller manager and zone manager come from the city.
    /// Then initialises the zone effects, and sets the level altitude from the region's centre if it is still 0.
    pub fn init(&mut self) -> bool {
        if self.initialized {
            return true;
        }
        self.initialized = true;
        if self.city.is_none() {
            self.city = ctx().try_city();
        }
        if self.occupants.is_none() {
            self.occupants = ctx().try_occupant_manager();
        }
        if self.terrain.is_none() {
            self.terrain = ctx().try_terrain();
        }
        if self.pollution.is_none() {
            self.pollution = ctx().try_pollution_sim();
        }
        if self.effects.is_none() {
            self.effects = ctx().try_effects_manager();
        }
        let city = self.city.clone().expect("cSC4LandfillZone +0x90");
        if self.automata.is_none() {
            self.automata = city.get_automata_controller_manager();
        }
        if self.zone_manager.is_none() {
            self.zone_manager = city.get_zone_manager();
        }
        self.init_zone_effects();
        if self.level_altitude == 0.0 {
            let b = self.reg().bounds;
            let (mut x, mut z) = (0.0f32, 0.0f32);
            city.cell_center_to_position(i32::midpoint(b.x2, b.x1), i32::midpoint(b.y2, b.y1), &mut x, &mut z);
            self.level_altitude = self.terrain.as_ref().expect("+0x98").get_altitude(x, z);
        }
        true
    }

    /// Stops and releases the seagulls effect.
    /// If the automata manager is present, deactivates and removes the garbage truck generator and attractor. The manager is held through a clone of its Rc while this happens.
    pub fn shutdown_zone_effects(&mut self) {
        if let Some(fx) = self.seagulls.take() {
            fx.stop(VisualEffectTransitionType(1));
        }
        let Some(acm) = self.automata.clone() else { return };
        if let Some(g) = self.truck_generator.take() {
            g.activate(false);
            acm.remove_controller_instance(Some(&g));
        }
        if let Some(a) = self.truck_attractor.take() {
            a.activate(false);
            acm.remove_controller_instance(Some(&a));
        }
    }

    /// Removes the zot from the city's prop manager and releases it.
    pub fn remove_zot(&mut self) {
        let Some(zot) = self.zot.clone() else { return };
        if let Some(pm) = self.city.as_ref().and_then(|c| c.get_prop_manager()) {
            pm.remove_prop_a(Some(&zot));
        }
        self.zot = None;
    }

    /// Shuts down the zone effects. If the zone was initialised, also removes the zot, frees the region and releases every service.
    pub fn shutdown(&mut self) -> bool {
        self.shutdown_zone_effects();
        if !self.initialized {
            return true;
        }
        self.initialized = false;
        self.remove_zot();
        self.region = None;
        self.zone_manager = None;
        self.automata = None;
        self.effects = None;
        self.pollution = None;
        self.terrain = None;
        self.occupants = None;
        self.city = None;
        true
    }

    /// Writes version 4, the rectangle, and one byte per cell in [x1, x2) x [y1, y2), compared as unsigned.
    /// Then writes `heaps_x`, `heaps_z`, the heaps, the connected flag and the zot. Returns true if the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        let b = self.reg().bounds;
        // operator<<(OStream&, GridRect<int> const&): x1, y1, x2, y2 (Read's GetSint32 order).
        s.set_sint32(b.x1);
        s.set_sint32(b.y1);
        s.set_sint32(b.x2);
        s.set_sint32(b.y2);
        let mut x = b.x1.cast_unsigned();
        while x < self.reg().bounds.x2.cast_unsigned() {
            let mut z = self.reg().bounds.y1.cast_unsigned();
            while z < self.reg().bounds.y2.cast_unsigned() {
                let r = self.reg();
                let bit = r.is_cell_set(
                    x.wrapping_sub(r.bounds.x1.cast_unsigned()),
                    z.wrapping_sub(r.bounds.y1.cast_unsigned()),
                );
                s.set_uint8(u8::from(bit));
                z += 1;
            }
            x += 1;
        }
        s.set_sint32(self.heaps_x);
        s.set_sint32(self.heaps_z);
        for h in &self.heaps {
            h.write(s);
        }
        s.set_uint8(u8::from(self.connected));
        ::av_lib::load_save::write_serializable_rc(s, self.zot.as_ref());
        !s.get_error()
    }

    /// Inverse of `write`. The region becomes a new cell map of size (x2 + 1 - x1) by (y2 + 1 - y1), initialised to true. Its cells in [x1, x2) x [y1, y2) take the bytes from the stream.
    /// Version 3 stores the connected flag as a byte. Version 4 and later store it as a bool and also read the zot, releasing any previous one.
    pub fn read(&mut self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        let mut b = GridRect::<i32>::default();
        s.get_sint32(&mut b.x1);
        s.get_sint32(&mut b.y1);
        s.get_sint32(&mut b.x2);
        s.get_sint32(&mut b.y2);
        let mut cm = framework::landfill_zone::BoolCellMap::new(
            (b.x2.cast_unsigned()).wrapping_add(1).wrapping_sub(b.x1.cast_unsigned()),
            (b.y2.cast_unsigned()).wrapping_add(1).wrapping_sub(b.y1.cast_unsigned()),
            true,
        );
        let region = CellRegion::<i32> {
            bounds: b,
            unused_10: 0,
            width: cm.size_x,
            height: cm.size_z,
            row_word_count: cm.words,
            rows: std::mem::take(&mut cm.cells),
        };
        self.region = Some(Box::new(region));
        let mut x = b.x1.cast_unsigned();
        while x < b.x2.cast_unsigned() {
            let mut z = b.y1.cast_unsigned();
            while z < b.y2.cast_unsigned() {
                let mut v = 0u8;
                s.get_uint8(&mut v);
                let r = self.region.as_deref_mut().expect("region");
                let dx = x.wrapping_sub(r.bounds.x1.cast_unsigned()) as usize;
                let dz = z.wrapping_sub(r.bounds.y1.cast_unsigned());
                let w = &mut r.rows[dx][(dz >> 5) as usize];
                if v == 0 {
                    *w &= !(1u32 << (dz & 31));
                } else {
                    *w |= 1u32 << (dz & 31);
                }
                z += 1;
            }
            x += 1;
        }
        s.get_sint32(&mut self.heaps_x);
        s.get_sint32(&mut self.heaps_z);
        self.heap_count = self.heaps_x.wrapping_mul(self.heaps_z);
        // The local heap is reused across reads: a failed Read keeps the previous fields.
        let mut h = GarbageHeap { valid: true, ..Default::default() };
        for _ in 0..self.heap_count.max(0) {
            h.read(s);
            self.heaps.push(h);
        }
        if version == 3 {
            let mut v = 0u8;
            s.get_uint8(&mut v);
            self.connected = v != 0;
        }
        if version >= 4 {
            let mut v = 0u8;
            s.get_uint8(&mut v);
            self.connected = v != 0;
            self.zot = None;
            let out: Option<Rc<dyn OccupantInterface>> =
                ::av_lib::load_save::read_serializable_as(s, 0x26bb_767e, false).ok().flatten();
            self.zot = out;
        }
        !s.get_error()
    }

    /// Cached while not dirty; otherwise counts the set cells of the region over `[x1, x2] x [y1, y2]` (inclusive, signed).
    pub fn get_cell_count(&mut self) -> i32 {
        if !self.cell_count_dirty {
            return self.cell_count;
        }
        self.cell_count = 0;
        let b = self.reg().bounds;
        if b.x1 > b.x2 {
            self.cell_count_dirty = false;
            return 0;
        }
        let mut n = 0i32;
        let r = self.reg();
        let mut x = b.x1;
        loop {
            let mut z = b.y1;
            if z <= b.y2 {
                loop {
                    if r.is_cell_set(x.wrapping_sub(b.x1).cast_unsigned(), z.wrapping_sub(b.y1).cast_unsigned()) {
                        n = n.wrapping_add(1);
                    }
                    if z >= b.y2 {
                        break;
                    }
                    z += 1;
                }
            }
            let more = x < b.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
        self.cell_count = n;
        self.cell_count_dirty = false;
        n
    }

    /// Returns `round(cells * tile capacity / valid_heaps)`, rounded to the nearest integer using single-precision float arithmetic; 0 when there are no valid heaps.
    pub fn calculate_garbage_heap_capacity(&mut self, valid_heaps: i32) -> i32 {
        if valid_heaps <= 0 {
            return 0;
        }
        let cells = self.get_cell_count().cast_unsigned();
        let cap = ctx().pollution_sim().get_landfill_tile_capacity().cast_unsigned();
        let v = (cap.wrapping_mul(cells)).to_f32_lossy() / valid_heaps.to_f32_lossy() + ROUND_MAGIC;
        (v.to_bits().cast_signed()).wrapping_sub(0x4b40_0000)
    }

    pub fn get_num_valid_heaps(&self) -> i32 {
        (0..self.heap_count.max(0).wrap::<usize>()).map(|i| i32::from(self.heaps[i].valid)).sum()
    }

    /// Every valid heap gets the per-heap capacity; garbage above it goes back to the pollution simulator (`AddToGarbageSupply`). Capacity = per-heap * valid heaps.
    pub fn recalculate_capacity(&mut self) -> u32 {
        let valid = self.get_num_valid_heaps();
        let per = self.calculate_garbage_heap_capacity(valid).cast_unsigned();
        for i in 0..self.heaps.len() {
            let h = &mut self.heaps[i];
            h.capacity = if h.valid { per } else { 0 };
            if h.garbage > h.capacity {
                let extra = h.garbage - h.capacity;
                h.garbage = h.capacity;
                self.pollution.as_ref().expect("+0xa0").add_to_garbage_supply(extra.cast_signed());
            }
        }
        self.capacity = per.wrapping_mul(valid.cast_unsigned());
        self.capacity
    }

    /// Removes the cell's landfill tile occupant (type `0x6a11bd2b`, removal flags 1 and 3) and clears the cell's active-landfill bit in the pollution simulator.
    pub fn remove_landfill_tile(&mut self, x: i32, z: i32) {
        let om = self.occupants.clone().expect("+0xa8");
        let mut o = None;
        if om.get_first_occupant_by_standard_city_cell(&mut o, x, z, OCCUPANT_TYPE_LANDFILL) {
            om.remove_occupant(o.as_ref(), true, 3);
        }
        self.pollution.as_ref().expect("+0xa0").set_is_active_landfill(x.cast_unsigned(), z.cast_unsigned(), false);
    }

    /// Places a lot base texture occupant at (x, z) with texture `0x1005`, usage 1 and alpha from the zone manager. An existing framework base-texture occupant is reused, otherwise a new one is created. Inserted, or moved when already in the city.
    pub fn set_empty_cell_texture(&mut self, x: i32, z: i32) {
        let zm = ctx().zone_manager();
        let spec = empty_cell_texture_spec(x, z, zm.get_zone_display_alpha().trunc::<u8>());
        let t = new_lot_base_texture_occupant();
        let occ = t.as_occupant().expect("AsOccupant");
        occ.init();
        t.set_usage(1);
        t.set_texture_specification(std::slice::from_ref(&spec), None);
        let occ = t.as_occupant().expect("AsOccupant");
        let om = self.occupants.as_ref().expect("+0xa8");
        if occ.is_flag_set(1) {
            om.move_occupant(Some(&occ), false);
            occ.post_occupant_message(0x99ef_1145, 0);
        } else {
            om.insert_occupant(Some(&occ), u32::from(false));
        }
    }

    /// Removes every occupant of type `0x74758926` in the cell (removal flags 1 and 3), then releases the list.
    pub fn remove_incompatible_occupants(&mut self, x: i32, z: i32) {
        let om = self.occupants.clone().expect("+0xa8");
        let mut list = Vec::new();
        let cell = [x, z];
        if om.get_occupants_by_standard_city_cells(&mut list, Some(&cell), Some(&cell), 0x7475_8926, u32::MAX) {
            for o in &list {
                om.remove_occupant(Some(o), true, 3);
            }
            om.release_occupant_list(&mut list);
        }
    }

    /// Removes incompatible occupants first. The empty tile (rule 0's id, the first entry of the landfill
    /// tile rule table) only gets the base texture when the cell has no lot base texture (a lookup for
    /// occupant type `0x497f6d9d`; if one is found it is released), then returns true.
    /// Any other id: a resource lookup of `{0x6534284a, 0x07bddf1c, id}` as an exemplar of type
    /// `0xa52160f5`. When found, creates a landfill occupant with that id and rotation, adds a
    /// reference, sets its default exemplar, and sets flag 4.
    /// Rule 0's id is checked again: for the empty tile, sets removal flags 1, marks the cell as not
    /// active landfill, sets the related cell value to 1, and sets the empty cell texture. Otherwise sets
    /// removal flags 2, marks the cell as active landfill, and sets the related cell value to 0.
    /// Then the occupant is positioned at the cell centre at the terrain's altitude, initialised,
    /// released, and the exemplar released. Finally it is inserted into the cell and the insert result is
    /// returned.
    /// Without an exemplar the null occupant would be dereferenced and the call crashes.
    pub fn create_landfill_occupant(&mut self, x: i32, z: i32, id: u32, rotation: i32) -> bool {
        self.remove_incompatible_occupants(x, z);
        if empty_tile_id().cast_unsigned() == id {
            let mut o = None;
            let found = self.occupants.as_ref().expect("+0xa8").get_first_occupant_by_standard_city_cell(
                &mut o,
                x,
                z,
                OCCUPANT_TYPE_LOT_BASE_TEXTURE,
            );
            if !found {
                self.set_empty_cell_texture(x, z);
            }
            // The occupant lookup returns an `Rc`; dropping `o` here releases the found occupant.
            return true;
        }
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x07bd_df1c, instance_id: id };
        let ex = ::av_res::exemplar_cache::sp_rm_slots()
            .expect("SL::spRM")
            .get_resource(&key, IID_ISC_RES_EXEMPLAR)
            .and_then(|b| b.role::<dyn ResExemplarInterface>());
        // No exemplar: the original calls slot 5 of a null occupant (crash).
        let ex = ex.expect("cSC4LandfillZone::CreateLandfillOccupant: null cSC4LandfillOccupant (original crashes)");
        let lo = crate::landfill_occupant::LandfillOccupant::new(id, rotation);
        lo.occ.holder().set_default_exemplar(Some(&ex));
        let occ = lo.as_occupant().expect("AsOccupant");
        occ.set_flag(4);
        let pollution = self.pollution.clone().expect("+0xa0");
        if empty_tile_id().cast_unsigned() == id {
            occ.set_removal_flags(1);
            pollution.set_is_active_landfill(x.cast_unsigned(), z.cast_unsigned(), false);
            lo.set_empty_landfill_tile(true);
            self.set_empty_cell_texture(x, z);
        } else {
            occ.set_removal_flags(2);
            pollution.set_is_active_landfill(x.cast_unsigned(), z.cast_unsigned(), true);
            lo.set_empty_landfill_tile(false);
        }
        let (mut px, mut pz) = (0.0f32, 0.0f32);
        self.city.as_ref().expect("+0x90").cell_center_to_position(x, z, &mut px, &mut pz);
        let py = self.terrain.as_ref().expect("+0x98").get_altitude(px, pz);
        occ.set_position(&[px, py, pz]);
        LandfillOccupantInterface::init(&*lo);
        // The resource lookup does not add a reference, so `ex` is dropped here to release it, as in the crate's other resource lookups.
        drop(ex);
        let occ = lo.as_occupant().expect("AsOccupant");
        self.occupants.as_ref().expect("+0xa8").insert_occupant(Some(&occ), 0)
    }

    /// The 4-bit neighbour mask of the four landfill tiles around a heap. Each of the four corner tiles takes a mask of the full heaps touching it: this heap's own flag at bit 4 of (x, z), bit 2 of (x+1, z), bit 8 of (x, z+1), and bit 1 of (x+1, z+1); the eight neighbours fill the other bits.
    /// The rule table then gives the texture and rotation, and each corner tile is removed and recreated at (x, z), (x+1, z), (x, z+1), (x+1, z+1). The rule for mask 0 is rerolled first when it is the random tile.
    pub fn update_surrounding_tiles(&mut self, heap: &GarbageHeap) -> bool {
        let full = |zone: &Self, x: i32, z: i32| heap_index(zone, x, z).is_some_and(|i| zone.heaps[i].full);
        let x = heap.x.cast_signed();
        let z = heap.z.cast_signed();
        let me = u32::from(heap.full);
        let (mut m11, mut m10, mut m01, mut m00) = (me, me << 1, me * 8, me * 4);
        if full(self, x - 1, z - 1) {
            m00 |= 1;
        }
        if full(self, x - 1, z) {
            m00 |= 2;
            m01 |= 1;
        }
        if full(self, x, z - 1) {
            m00 |= 8;
            m10 |= 1;
        }
        if full(self, x + 1, z - 1) {
            m10 |= 8;
        }
        if full(self, x + 1, z) {
            m11 |= 8;
            m10 |= 4;
        }
        if full(self, x - 1, z + 1) {
            m01 |= 2;
        }
        if full(self, x, z + 1) {
            m01 |= 4;
            m11 |= 2;
        }
        if full(self, x + 1, z + 1) {
            m11 |= 4;
        }
        let b = self.reg().bounds;
        let (cx, cz) = (x.wrapping_add(b.x1), b.y1.wrapping_add(z));
        tile_rule(0);
        let (id, rot) = tile_rule(m00);
        self.remove_landfill_tile(cx, cz);
        self.create_landfill_occupant(cx, cz, id.cast_unsigned(), rot);
        let (id, rot) = tile_rule(m10);
        self.remove_landfill_tile(cx + 1, cz);
        self.create_landfill_occupant(cx + 1, cz, id.cast_unsigned(), rot);
        let (id, rot) = tile_rule(m01);
        self.remove_landfill_tile(cx, cz + 1);
        self.create_landfill_occupant(cx, cz + 1, id.cast_unsigned(), rot);
        let (id, rot) = tile_rule(m11);
        self.remove_landfill_tile(cx + 1, cz + 1);
        self.create_landfill_occupant(cx + 1, cz + 1, id.cast_unsigned(), rot)
    }

    /// The cost property `0xea54d286` (a 64-bit value) of the cell's landfill tile occupant, else the default landfill tile cost.
    pub fn get_landfill_tile_cost(&self, x: i32, z: i32) -> u64 {
        let def = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.landfill_zone_k_default_landfill_tile_cost));
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager");
        let mut o = None;
        if om.get_first_occupant_by_standard_city_cell(&mut o, x, z, OCCUPANT_TYPE_LANDFILL) {
            let mut v = def.cast_signed();
            let h = o.as_ref().expect("occupant").as_property_holder().expect("AsPropertyHolder");
            if prop_i64(&*h, 0xea54_d286, &mut v) {
                return v.cast_unsigned();
            }
        }
        def
    }

    /// The sum of the tile cost of every set cell over `[x1, x2] x [y1, y2]` (inclusive).
    pub fn get_maintenance_cost(&self) -> i64 {
        let b = self.reg().bounds;
        if b.x1 > b.x2 {
            return 0;
        }
        let mut sum = 0u64;
        let mut x = b.x1;
        loop {
            let mut z = b.y1;
            if z <= b.y2 {
                loop {
                    if self
                        .reg()
                        .is_cell_set(x.wrapping_sub(b.x1).cast_unsigned(), z.wrapping_sub(b.y1).cast_unsigned())
                    {
                        sum = sum.wrapping_add(self.get_landfill_tile_cost(x, z));
                    }
                    if z >= b.y2 {
                        break;
                    }
                    z += 1;
                }
            }
            let more = x < b.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
        sum.cast_signed()
    }

    /// The region grown by one cell in each 4-neighbour direction gives the traffic subnetworks; the zone is connected when one of them holds an occupant of any of the 12 developer types.
    pub fn is_zone_connected(&self) -> bool {
        let ts = ctx().traffic_sim();
        let mut r = self.reg().clone();
        r.inflate(0);
        let mut subnets = Vec::new();
        let mut counts = Vec::new();
        ts.get_subnetworks_in_region(&r, &mut subnets);
        for t in DEVELOPER_TYPES {
            ts.get_occupant_count_for_all_subnetworks(t, &mut counts);
            if subnets.iter().any(|&s| (counts.len().trunc::<u32>()) > s && counts[s as usize] != 0) {
                return true;
            }
        }
        false
    }

    /// Adds the zot prop when the landfill zone has none.
    /// The search starts at the region's centre, `((x1 + x2) / 2, (y1 + y2) / 2)` with signed truncation, and spirals outward to the first set cell. If the spiral runs out, the centre cell is used.
    /// The prop is placed at that cell's centre, 3 units above the terrain altitude at the nearest grid point. It is created as a lot prop with ID `0x107a0000` and stored as the zone's zot, then its removal flags are set to 3. There is no null check on the created prop.
    pub fn add_zot(&mut self) {
        if self.zot.is_some() {
            return;
        }
        let centre = |r: &CellRegion<i32>| {
            (r.bounds.x1.wrapping_add(r.bounds.x2) / 2, r.bounds.y1.wrapping_add(r.bounds.y2) / 2)
        };
        let b = self.reg().bounds;
        let (cx, cz) = centre(self.reg());
        // The spiral iterator is set up with the region's bounds (a maximum below its minimum is raised to the minimum) and starts at the centre. A centre outside the bounds makes it finished immediately.
        // The unused byte (= 1) is not kept by this struct, since the iterator's next and end checks do not read it.
        let max_x = if b.x1 > b.x2 { b.x1 } else { b.x2 };
        let max_z = if b.y2 < b.y1 { b.y1 } else { b.y2 };
        let mut it = ::av_automata::watercraft::SpiralIterator {
            cur_x: cx,
            cur_z: cz,
            leg_end_x: cx.wrapping_add(1),
            leg_end_z: cz,
            min_x: b.x1,
            min_z: b.y1,
            max_x,
            max_z,
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
        };
        if b.x1 > cx || b.y1 > cz || max_x < cx || max_z < cz {
            it.state = 2;
            it.blocked_mask = 15;
        }
        let (mut x, mut z) = (cx, cz);
        while !cell_set(self.reg(), x, z) {
            if !it.get_next(&mut x, &mut z) {
                (x, z) = centre(self.reg());
                break;
            }
        }
        let (mut px, mut pz) = (0.0f32, 0.0f32);
        self.city.as_ref().expect("+0x90").cell_center_to_position(x, z, &mut px, &mut pz);
        let py = ctx().terrain().get_altitude_at_nearest_grid(px, pz) + 3.0f32;
        let pos = [px, py, pz];
        // The view rotation, read from the view utilities as the lot developer does.
        let (mut zoom, mut rotation) = (0i32, 0i32);
        ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
        let pm = ctx().prop_manager();
        let occ = pm.add_lot_prop_rc(ZOT_PROP_TYPE, &pos, rotation);
        // The zot is set to a clone of `occ` (the reference-counted clone, dropped the same way as in remove_zot); the previous zot is empty at this point.
        self.zot = occ.clone();
        occ.expect("AddLotProp: null zot (the original crashes on SetRemovalFlags)").set_removal_flags(3);
    }

    /// The garbage of all heaps is spread again over the valid ones, `sum(capacity) / valid` each, in order, until it runs out (heaps past it keep theirs).
    pub fn redistribute_garbage(&mut self) {
        if self.heaps.is_empty() {
            return;
        }
        let mut cap = 0i32;
        let mut left = 0i32;
        for h in &self.heaps {
            cap = cap.wrapping_add(h.capacity.cast_signed());
            left = left.wrapping_add(h.garbage.cast_signed());
        }
        if left <= 0 {
            return;
        }
        let mut valid = 0i32;
        if self.heap_count > 0 {
            for i in 0..self.heap_count.wrap::<usize>() {
                valid += i32::from(self.heaps[i].valid);
            }
        }
        if valid <= 0 {
            return;
        }
        let per = cap / valid;
        for h in &mut self.heaps {
            if h.valid {
                let v = per.min(left);
                left -= v;
                h.garbage = v.cast_unsigned();
            }
        }
    }

    /// The zot follows the connection; every valid heap decays, then (if connected) takes up to the month's limit from `garbage` (reported to the pollution simulator); a heap that becomes full or empty retiles its corners.
    /// The month's limit is the cell count times the landfill developer's tuned per-tile maximum.
    /// Then `RedistributeGarbage`.
    pub fn update_zone(&mut self, garbage: &mut i32) {
        self.connected = self.is_zone_connected();
        if self.connected {
            self.remove_zot();
        } else {
            self.add_zot();
        }
        let cells = self.get_cell_count();
        let mut room = (*garbage).min(cells.wrapping_mul(max_garbage_to_take_per_month_per_tile().cast_signed()));
        for i in 0..self.heaps.len() {
            if !self.heaps[i].valid {
                continue;
            }
            self.heaps[i].decay_garbage();
            let free = self.heaps[i].capacity.wrapping_sub(self.heaps[i].garbage).cast_signed();
            let mut took = 0i32;
            if free != 0 && room > 0 && self.connected {
                took = if free.cast_unsigned() >= room.cast_unsigned() { room } else { free };
                let h = &mut self.heaps[i];
                h.garbage = h.garbage.wrapping_add(took.cast_unsigned());
                let p = self.pollution.as_ref().expect("+0xa0");
                p.add_to_garbage_supply(took.wrapping_neg());
                p.garbage_put_in_landfill(took);
            }
            *garbage -= took;
            room -= took;
            let h = self.heaps[i];
            if (h.garbage == 0) == h.full {
                self.heaps[i].full = !h.full;
                let h = self.heaps[i];
                self.update_surrounding_tiles(&h);
            }
        }
        self.redistribute_garbage();
    }

    /// Reports the free, used and total capacity summed over all heaps.
    pub fn get_capacity(&self, free: &mut i32, used: &mut i32, total: &mut i32) {
        *used = 0;
        *total = 0;
        *free = 0;
        for h in &self.heaps {
            *free = free.wrapping_add(h.capacity.wrapping_sub(h.garbage).cast_signed());
            *total = total.wrapping_add(h.capacity.cast_signed());
            *used = used.wrapping_add(h.garbage.cast_signed());
        }
    }

    /// The heaps at (dx, dz), (dx, dz-1), (dx-1, dz) and (dx-1, dz-1) of a cell lose their valid flag. The bounds tests (`heaps_x >= dx`, `heaps_z >= dz`) are off by one on the -1 sides and are kept as is.
    pub fn invalidate_surrounding_heaps(&mut self, x: i32, z: i32) {
        let b = self.reg().bounds;
        let dx = x.wrapping_sub(b.x1);
        if dx < 0 {
            return;
        }
        let dz = z.wrapping_sub(b.y1);
        let (w, hz) = (self.heaps_x, self.heaps_z);
        let idx = |zz: i32, xx: i32| (zz.wrapping_mul(w).wrapping_add(xx) as isize).cast_unsigned();
        if dz >= 0 && w > dx && hz > dz {
            self.heaps[idx(dz, dx)].valid = false;
        }
        if dz > 0 && w > dx && hz >= dz {
            self.heaps[idx(dz - 1, dx)].valid = false;
        }
        if dx <= 0 {
            return;
        }
        if dz >= 0 && w >= dx && hz > dz {
            self.heaps[idx(dz, dx - 1)].valid = false;
        }
        if dz <= 0 || w < dx || hz < dz {
            return;
        }
        self.heaps[idx(dz - 1, dx - 1)].valid = false;
    }

    /// Stores the altitude. With `set_altitude`, the rect clamped to the city is passed to the terrain's set-altitude (flags true, 5); otherwise the lot developer's area levelling is applied to the rect with `0, true, true` and `FLT_MAX` as arguments.
    pub fn level_rect(&mut self, r: &GridRect<i32>, altitude: f32, set_altitude: bool) {
        self.level_altitude = altitude;
        let city = self.city.clone().expect("+0x90");
        let mut c = GridRect {
            x1: r.x1.max(0),
            y1: r.y1.max(0),
            x2: if r.x2 < city.cell_count_x() { r.x2 } else { city.cell_count_x() },
            y2: if r.y2 < city.cell_count_z() { r.y2 } else { city.cell_count_z() },
        };
        if !set_altitude {
            let bds = ctx().building_development_sim();
            let ld = bds.get_lot_developer().expect("GetLotDeveloper");
            ld.attempt_area_levelling(r, 0.0, true, true, f32::MAX, None);
            return;
        }
        self.terrain.as_ref().expect("+0x98").set_altitude_rect(&mut c, altitude, true, 5);
    }
}

// ---------------------------------------------------------------- LandfillZone (R-O0-04b)

/// Occupant type of landfill tile occupants.
const LANDFILL_TILE_OCCUPANT_TYPE: u32 = 0x6a11_bd2b;
/// Occupant type of the lot base texture.
const LOT_BASE_TEXTURE_OCCUPANT_TYPE: u32 = 0x497f_6d9d;
/// The zone type of a landfill.
const LANDFILL_ZONE_TYPE: i32 = 14;
/// Network type the traffic network looks for under a landfill cell.
const ROAD_NETWORK_TYPE: u32 = 0x1f4f;
/// Height difference above which a landfill tile reacts to the terrain (0.25).
const TERRAIN_CHANGE_TOLERANCE: f32 = 0.25;

/// Sets whether landfill tiles move with the terrain (see the static above).
pub fn set_move_with_terrain(v: bool) {
    THREAD_STATE.with(|tls| tls.landfill_zone_k_move_with_terrain.set(v));
}

/// Clears the cell's bit: `cell & (0xfffffffe rol dz)`, with no bounds test; the shift count is `dz & 31`.
fn clear_cell(r: &mut CellRegion<i32>, x: i32, z: i32) {
    let dx = x.wrapping_sub(r.bounds.x1).cast_unsigned();
    let dz = z.wrapping_sub(r.bounds.y1).cast_unsigned();
    r.rows[dx as usize][(dz >> 5) as usize] &= 0xffff_fffeu32.rotate_left(dz & 31);
}

/// Sets the cell's bit (`cell |= 1 << dz`, relative to the region bounds) with no bounds test.
fn set_cell(r: &mut CellRegion<i32>, x: i32, z: i32) {
    let dx = x.wrapping_sub(r.bounds.x1).cast_unsigned();
    let dz = z.wrapping_sub(r.bounds.y1).cast_unsigned();
    r.rows[dx as usize][(dz >> 5) as usize] |= 1u32 << (dz & 31);
}

/// The inline cell test of the zone functions: relative to the bounds, unsigned against
/// width/height, `bt` (bit `dz & 31`).
fn cell_set(r: &CellRegion<i32>, x: i32, z: i32) -> bool {
    r.is_cell_set(x.wrapping_sub(r.bounds.x1).cast_unsigned(), z.wrapping_sub(r.bounds.y1).cast_unsigned())
}

impl LandfillZone {
    /// Adds a region to the zone. Removes the zot first. The region becomes the union rect of old and new (mins and maxes), with a new cell map of `x2 + 1 - x1` by `y2 + 1 - y1`, all false; the old cells and the new ones are copied in.
    /// Each new cell is levelled to the zone's altitude (level rect of the 1x1 rect, false). The heaps are rebuilt for the new size, z outer, with coordinates set, valid, and the fill fields zeroed.
    /// Old heaps, copied beforehand, are written back at the index computed from the old width, keeping their old coordinates even when the origin moved; each copies 28 bytes from offset 8. Every unset cell of the new rect invalidates its heaps; the cell count goes dirty.
    pub fn add_region_to_zone(&mut self, add: &CellRegion<i32>) {
        self.remove_zot();
        let old_count = self.heap_count.cast_unsigned();
        let old_heaps = self.heaps.clone();
        let old = self.reg();
        let b = old.bounds;
        let x1 = if b.x1 < add.bounds.x1 { b.x1 } else { add.bounds.x1 };
        let y1 = if b.y1 < add.bounds.y1 { b.y1 } else { add.bounds.y1 };
        let x2 = if b.x2 > add.bounds.x2 { b.x2 } else { add.bounds.x2 };
        let y2 = if b.y2 <= add.bounds.y2 { add.bounds.y2 } else { b.y2 };
        let mut cm = framework::landfill_zone::BoolCellMap::new(
            (1i32.wrapping_sub(x1).wrapping_add(x2)).cast_unsigned(),
            (1i32.wrapping_sub(y1).wrapping_add(y2)).cast_unsigned(),
            false,
        );
        let mut region = CellRegion::<i32> {
            bounds: GridRect { x1, y1, x2, y2 },
            unused_10: 0,
            width: cm.size_x,
            height: cm.size_z,
            row_word_count: cm.words,
            rows: std::mem::take(&mut cm.cells),
        };
        // The old cells, over the old rect (inclusive, signed).
        if b.x1 <= b.x2 {
            let mut x = b.x1;
            loop {
                let mut z = b.y1;
                if z <= b.y2 {
                    loop {
                        if cell_set(old, x, z) {
                            set_cell(&mut region, x, z);
                        }
                        if z >= b.y2 {
                            break;
                        }
                        z += 1;
                    }
                }
                let more = x < b.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        // The added cells, each levelled.
        let a = add.bounds;
        if a.x1 <= a.x2 {
            let mut x = a.x1;
            loop {
                let mut z = a.y1;
                if z <= a.y2 {
                    loop {
                        if cell_set(add, x, z) {
                            set_cell(&mut region, x, z);
                            let r = GridRect { x1: x, y1: z, x2: x.wrapping_add(1), y2: z.wrapping_add(1) };
                            let alt = self.level_altitude;
                            self.level_rect(&r, alt, false);
                        }
                        if z >= a.y2 {
                            break;
                        }
                        z += 1;
                    }
                }
                if x >= a.x2 {
                    break;
                }
                x += 1;
            }
        }
        self.region = Some(Box::new(region));
        self.heaps_x = x2.wrapping_sub(x1);
        self.heaps_z = y2.wrapping_sub(y1);
        self.heap_count = self.heaps_x.wrapping_mul(self.heaps_z);
        self.heaps.clear();
        for hz in 0..self.heaps_z {
            if self.heaps_x > 0 {
                for hx in 0..self.heaps_x {
                    self.heaps.push(GarbageHeap {
                        x: hx.cast_unsigned(),
                        z: hz.cast_unsigned(),
                        valid: true,
                        ..Default::default()
                    });
                }
            }
        }
        for h in old_heaps.iter().take(old_count as usize) {
            let i = i64::from(h.z.cast_signed())
                .wrapping_mul(i64::from(self.heaps_x))
                .wrapping_add(i64::from(h.x.cast_signed()));
            self.heaps[i.wrap::<usize>()] = *h;
        }
        let nb = self.reg().bounds;
        if nb.x1 <= nb.x2 {
            let mut x = nb.x1;
            loop {
                let mut z = nb.y1;
                if z <= nb.y2 {
                    loop {
                        if !cell_set(self.reg(), x, z) {
                            self.invalidate_surrounding_heaps(x, z);
                        }
                        if z >= self.reg().bounds.y2 {
                            break;
                        }
                        z += 1;
                    }
                }
                let more = x < self.reg().bounds.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        self.cell_count_dirty = true;
    }

    /// Removes the cell's lot base texture occupants (type `0x497f6d9d`, mask -1). When some are found and the lookup succeeded, each one that answers the lot base texture occupant interface (`0x097f6d98`) with usage 1 is removed (flags 1 and 3). The list is released, dropping its references one by one.
    pub fn remove_base_texture(&mut self, x: i32, z: i32) {
        let om = self.occupants.clone().expect("cSC4LandfillZone +0xa8");
        let cell = [x, z];
        let mut list = Vec::new();
        let ok = om.get_occupants_by_standard_city_cells(
            &mut list,
            Some(&cell),
            Some(&cell),
            LOT_BASE_TEXTURE_OCCUPANT_TYPE,
            u32::MAX,
        );
        if list.is_empty() || !ok {
            return;
        }
        for o in &list {
            if let Some(t) = o.as_lot_base_texture_occupant()
                && t.get_usage() == 1
            {
                om.remove_occupant(t.as_occupant().as_ref(), true, 3);
            }
        }
    }

    /// Removes the zot first. With `remove_tiles`, removes the landfill tile and base texture. Clears the cell's bit (no bounds test) and invalidates its heaps.
    /// With `dezone`, the zone manager places zone 0 on a 1x1 region of the cell (with the place-zone flags `true, true, false, true, false` and no extra arguments). The cell count goes dirty.
    pub fn dezone_cell(&mut self, x: i32, z: i32, dezone: bool, remove_tiles: bool) {
        self.remove_zot();
        if remove_tiles {
            self.remove_landfill_tile(x, z);
            self.remove_base_texture(x, z);
        }
        clear_cell(self.region.as_deref_mut().expect("cSC4LandfillZone +0x10"), x, z);
        self.invalidate_surrounding_heaps(x, z);
        if dezone {
            let zm = self.city.as_ref().expect("cSC4LandfillZone +0x90").get_zone_manager().expect("GetZoneManager");
            let mut r = CellRegion::<i32> {
                bounds: GridRect { x1: x, y1: z, x2: x, y2: z },
                unused_10: 0,
                width: 1,
                height: 1,
                row_word_count: 1,
                rows: vec![vec![0xffff_ffff]],
            };
            zm.place_zone(&mut r, 0, true, true, false, true, false, None, None, None);
        }
        self.cell_count_dirty = true;
    }

    /// Only for a set cell. With no landfill tile, the cell is dezoned, removing tiles. If a landfill occupant is present, its height is compared with the terrain altitude at the cell (nearest grid point): when the difference is at least 0.25, an empty tile is dezoned.
    /// Otherwise, when tiles move with the terrain, the tile is moved to the altitude but never below sea level (a NaN altitude takes sea level), then the move is applied and occupant message `0x99ef1145` is posted. The sea level is read before the test.
    pub fn handle_cell_terrain_change(&mut self, x: i32, z: i32) {
        if !cell_set(self.reg(), x, z) {
            return;
        }
        let om = self.occupants.clone().expect("cSC4LandfillZone +0xa8");
        let mut occ = None;
        if !om.get_first_occupant_by_standard_city_cell(&mut occ, x, z, LANDFILL_TILE_OCCUPANT_TYPE) {
            self.dezone_cell(x, z, true, true);
            return;
        }
        let occ = occ.expect("GetFirstOccupantByStandardCityCell");
        let Some(tile) = occ.as_landfill_occupant() else {
            return;
        };
        let mut pos = [0.0f32; 3];
        tile.as_occupant().expect("AsOccupant").get_position(&mut pos);
        let terrain = self.terrain.clone().expect("cSC4LandfillZone +0x98");
        let alt = terrain.get_altitude_at_nearest_grid(pos[0], pos[2]);
        let y = pos[1];
        let sea = terrain.get_sea_level();
        if (y - alt).abs() >= TERRAIN_CHANGE_TOLERANCE {
            if tile.is_empty_landfill_tile() {
                self.dezone_cell(x, z, true, true);
            } else if THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.landfill_zone_k_move_with_terrain)) {
                pos[1] = if alt > sea { alt } else { sea };
                occ.set_position(&pos);
                om.move_occupant(Some(&occ), true);
                occ.post_occupant_message(<msg::OccupantChanged as MessageId>::ID, 0);
            }
        }
    }

    /// Each set cell in the intersection of the rect and the region (inclusive bounds) is handled as a terrain change.
    pub fn handle_terrain_change(&mut self, r: &GridRect<i32>) {
        let mut i = GridRect::<i32>::default();
        if !i.intersect_rect(r, &self.reg().bounds) {
            return;
        }
        if i.x1 > i.x2 {
            return;
        }
        let mut x = i.x1;
        loop {
            let mut z = i.y1;
            if z <= i.y2 {
                loop {
                    if cell_set(self.reg(), x, z) {
                        self.handle_cell_terrain_change(x, z);
                    }
                    let more = z < i.y2;
                    z = z.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = x < i.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Cached in a flag that starts set and is cleared by the first set cell found, which makes the result false; otherwise the result is true. The rect is read once.
    pub fn is_completely_dezoned(&mut self) -> bool {
        if self.completely_dezoned != 0 {
            return true;
        }
        self.completely_dezoned = 1;
        let r = self.region.as_deref().expect("cSC4LandfillZone +0x10");
        let b = r.bounds;
        if b.x1 > b.x2 {
            return true;
        }
        let mut x = b.x1;
        loop {
            if b.y1 <= b.y2 {
                let dx = x.wrapping_sub(b.x1).cast_unsigned();
                let mut dz = 0u32;
                loop {
                    if r.is_cell_set(dx, dz) {
                        self.completely_dezoned = 0;
                        return false;
                    }
                    let next = b.y1.wrapping_sub(1).wrapping_add(dz.cast_signed()).wrapping_add(1);
                    dz = dz.wrapping_add(1);
                    if next >= b.y2 {
                        break;
                    }
                }
            }
            let more = x < b.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
        true
    }

    /// Walks every cell of the region, inclusive of both ends.
    /// A set cell that is outside a landfill zone (zone type other than 14) or that holds a road loses its bit, without invalidating the heaps.
    /// A set cell with no landfill tile and no base texture has its incompatible occupants removed and an empty cell texture set.
    /// An unset cell invalidates the heaps.
    pub fn populate_zone(&mut self) {
        let b = self.reg().bounds;
        if b.x1 > b.x2 {
            return;
        }
        let mut x = b.x1;
        loop {
            let mut z = self.reg().bounds.y1;
            if z <= self.reg().bounds.y2 {
                loop {
                    let invalidate = if cell_set(self.reg(), x, z) {
                        let zm = self.zone_manager.clone().expect("cSC4LandfillZone +0xb0");
                        let cleared = zm.get_zone_type(x, z) != LANDFILL_ZONE_TYPE || {
                            let net = ctx().city().get_traffic_network();
                            net.expect("GetTrafficNetwork")
                                .find_network_occupant_of_type(x, z, ROAD_NETWORK_TYPE, true)
                                .is_some()
                        };
                        if cleared {
                            // The cell is cleared without invalidating the heaps.
                            clear_cell(self.region.as_deref_mut().expect("cSC4LandfillZone +0x10"), x, z);
                            false
                        } else {
                            let om = self.occupants.clone().expect("cSC4LandfillZone +0xa8");
                            let mut o = None;
                            if !om.get_first_occupant_by_standard_city_cell(&mut o, x, z, LANDFILL_TILE_OCCUPANT_TYPE) {
                                let mut o = None;
                                if !om.get_first_occupant_by_standard_city_cell(
                                    &mut o,
                                    x,
                                    z,
                                    LOT_BASE_TEXTURE_OCCUPANT_TYPE,
                                ) {
                                    self.remove_incompatible_occupants(x, z);
                                    self.set_empty_cell_texture(x, z);
                                }
                            }
                            // Re-checks whether the cell is set.
                            !cell_set(self.reg(), x, z)
                        }
                    } else {
                        true
                    };
                    if invalidate {
                        self.invalidate_surrounding_heaps(x, z);
                    }
                    let more = z < self.reg().bounds.y2;
                    z = z.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let more = x < self.reg().bounds.x2;
            x = x.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Sums `capacity - garbage` over the heaps, using wrapping integer arithmetic.
    pub fn get_available_capacity(&self) -> i32 {
        let mut n = 0i32;
        for h in &self.heaps {
            n = n.wrapping_add(h.capacity.cast_signed()).wrapping_sub(h.garbage.cast_signed());
        }
        n
    }
}

#[cfg(test)]
mod tests {}

#[cfg(test)]
mod tests_release {
    use super::*;

    /// Releasing decrements the count, and only shuts down when the count drops below 2.
    /// Shutdown clears initialized and frees the region. The count stays at 0 when already 0, and the comparison is unsigned, so it never wraps to `u32::MAX`.
    #[test]
    fn release_shuts_down_below_two() {
        let r = CellRegion::<i32>::default();
        let mut z = LandfillZone::new_with_region(&r);
        z.initialized = true;
        z.ref_count = 3;
        assert_eq!(z.release(), 2);
        assert!(z.initialized && z.region.is_some());
        assert_eq!(z.release(), 1);
        assert!(z.initialized && z.region.is_some());
        assert_eq!(z.release(), 0);
        assert_eq!(z.ref_count, 0);
        assert!(!z.initialized && z.region.is_none());

        let mut z = LandfillZone::new_with_region(&r);
        z.initialized = true;
        assert_eq!(z.release(), 0);
        assert_eq!(z.ref_count, 0);
        assert!(!z.initialized && z.region.is_none());
    }

    /// For version 4 and later, reads the occupant through the generic serializable-read helper, requesting the occupant interface, and stores the returned occupant in `zot`.
    #[test]
    fn read_v4_queries_occupant_iid_0x26bb767e() {
        use crate::flora_occupant::FloraOccupant;
        use std::cell::Cell;

        use std::rc::{Rc, Weak};

        struct Is {
            me: Weak<Is>,
            ver: Cell<u16>,
            occ: Rc<FloraOccupant>,
        }
        impl Object for Is {
            fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
                let me = Rc::clone(&self);
                (iid == IID_DB_SEGMENT_I_STREAM).then(|| framework::answer!(dyn DBSegmentIStreamInterface, me))
            }
        }
        impl IStream for Is {
            /// This stream seen as a segment stream, through the self handle.
            fn as_db_segment_i_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentIStreamInterface>> {
                self.me.upgrade().map(|me| me as Rc<dyn DBSegmentIStreamInterface>)
            }
            fn skip(&self, _: u32) -> bool {
                unreachable!()
            }
            fn get_sint8(&self, _: &mut i8) -> bool {
                unreachable!()
            }
            fn get_uint8(&self, out_byte: &mut u8) -> bool {
                *out_byte = 1;
                true
            }
            fn get_sint16(&self, _: &mut i16) -> bool {
                unreachable!()
            }
            fn get_uint16(&self, out: &mut u16) -> bool {
                *out = self.ver.get();
                true
            }
            fn get_sint32(&self, out: &mut i32) -> bool {
                *out = 0;
                true
            }
            fn get_uint32(&self, _: &mut u32) -> bool {
                unreachable!()
            }
            fn get_sint64(&self, _: &mut i64) -> bool {
                unreachable!()
            }
            fn get_uint64(&self, _: &mut u64) -> bool {
                unreachable!()
            }
            fn get_float32(&self, _: &mut f32) -> bool {
                unreachable!()
            }
            fn get_float64(&self, _: &mut f64) -> bool {
                unreachable!()
            }
            fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
                unreachable!()
            }
            fn get_gz_str(&self, _: &mut EngineString) -> bool {
                unreachable!()
            }
            fn get_gz_serializable(&self, _: &dyn Serializable) -> bool {
                unreachable!()
            }
            fn get_void(&self, _: &mut [u8]) -> bool {
                unreachable!()
            }
            fn get_error(&self) -> bool {
                false
            }
            fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
                unreachable!()
            }
            fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
                unreachable!()
            }
        }
        impl DBSegmentIStreamInterface for Is {
            fn skip(&self, _: u32) -> bool {
                unreachable!()
            }
            fn get_sint8(&self, _: &mut i8) -> bool {
                unreachable!()
            }
            fn get_uint8(&self, out_byte: &mut u8) -> bool {
                IStream::get_uint8(self, out_byte)
            }
            fn get_sint16(&self, _: &mut i16) -> bool {
                unreachable!()
            }
            fn get_uint16(&self, out: &mut u16) -> bool {
                IStream::get_uint16(self, out)
            }
            fn get_sint32(&self, out: &mut i32) -> bool {
                IStream::get_sint32(self, out)
            }
            fn get_uint32(&self, _: &mut u32) -> bool {
                unreachable!()
            }
            fn get_sint64(&self, _: &mut i64) -> bool {
                unreachable!()
            }
            fn get_uint64(&self, _: &mut u64) -> bool {
                unreachable!()
            }
            fn get_float32(&self, _: &mut f32) -> bool {
                unreachable!()
            }
            fn get_float64(&self, _: &mut f64) -> bool {
                unreachable!()
            }
            fn get_rz_char_str(&self, _: &mut [u8]) -> bool {
                unreachable!()
            }
            fn get_gz_str(&self, _: &mut EngineString) -> bool {
                unreachable!()
            }
            fn get_gz_serializable(&self, _: &dyn Serializable) -> bool {
                unreachable!()
            }
            fn get_void(&self, _: &mut [u8]) -> bool {
                unreachable!()
            }
            fn get_error(&self) -> bool {
                false
            }
            fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
                unreachable!()
            }
            fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
                unreachable!()
            }
            fn open(&self, _: Option<&Rc<dyn DBSegmentInterface>>, _: &PersistResourceKey) -> bool {
                unreachable!()
            }
            fn close(&self) -> bool {
                unreachable!()
            }
            fn is_open(&self) -> bool {
                unreachable!()
            }
            fn get_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
                unreachable!()
            }
            fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
                unreachable!()
            }
            fn read_gz_serializable(&self, out_serializable: &mut Option<Rc<dyn Serializable>>, _: bool) -> bool {
                *out_serializable = Some(self.occ.clone() as Rc<dyn Serializable>);
                true
            }
            fn read_res_key(&self, _: &mut PersistResourceKey) -> bool {
                unreachable!()
            }
            fn read_variant(&self, _: &dyn VariantInterface) -> bool {
                unreachable!()
            }
        }

        let occ = FloraOccupant::new();
        let occ_clone = occ.clone();
        let s = Rc::new_cyclic(|me| Is { me: me.clone(), ver: Cell::new(4), occ: occ_clone });
        let mut z = LandfillZone::new();
        assert!(z.read(&*s));
        assert!(z.connected);
        let zot = z.zot.expect("zot read via IID 0x26bb767e");
        assert_eq!(Rc::as_ptr(&zot).cast::<()>(), Rc::as_ptr(&occ).cast::<()>());
    }
}

#[cfg(test)]
mod tests_heap;
#[cfg(test)]
pub(crate) mod tests_support;
#[cfg(test)]
mod tests_tuned_values;
#[cfg(test)]
mod tests_zone;

#[cfg(test)]
mod tests_giant_cells;
