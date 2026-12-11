//! The zone manager holds the zone grid, the per-type counts and the exemplar's tunables; `PlaceZone` is the zoning path.

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::sim_grid::SimGrid;
use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use av_iface::*;
use framework::cast::*;
use framework::libcxx::ByAddress;
use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};
use framework::random::Random;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

// ---------------------------------------------------------------------------------------------
// Constants (from the machine code of the functions that use them)

/// The class ID this zone manager is identified by.
pub const CLSID_ZONE_MANAGER: u32 = 0x298f_9b2d;
/// Querying for the serializable interface returns the view of the object that implements it.
pub const IID_IGZ_SERIALIZABLE_QI: u32 = 0xe4fd_a3d4;
/// Querying for the message-target interface returns the message-target view of the object.
pub const IID_IGZ_MESSAGE_TARGET2_QI: u32 = 0x4522_94aa;
/// The notification registered in `Init` and removed in `Shutdown`, and the message type handled by `DoMessage` (occupant inserted).
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
/// `DoMessage`: the `GetData3` call that matters.
pub const MSG_DATA3_NETWORK: u32 = 0xc772_bf98;
/// `DoMessage`: IID of the interface lookup on the occupant (NetworkOccupantInterface).
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// `DoMessage`: HasAnyNetworkFlag(0x80200090) exits without rezoning.
pub const NETWORK_FLAGS_KEEP_ZONE: u32 = 0x8020_0090;
/// The message type used by `place_zone`.
pub const MSG_ZONE_CHANGE: u32 = <msg::ZoneChange as MessageId>::ID;
/// The network type mask used by `place_zone` when looking up the network occupant at a cell.
pub const NETWORK_TYPE_MASK: u32 = 0x1f4f;
/// The occupant type `place_zone` uses when fetching a cell's first occupant by standard city cell.
pub const OCCUPANT_TYPE_PLACEZONE: u32 = 0x6a11_bd2b;
/// The grid's element type is a signed 8-bit value. Init writes its class id into the grid.
pub const CLSID_SIM_GRID_SINT8: u32 = 0x49b9_e603;
/// The interface ID under which the zone grid is read back.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const READ_IID_ZONE_GRID: u32 = -910322790i32 as u32;
pub const READ_IID_CITY: u32 = 1723485621;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const READ_IID_OCCUPANT_MANAGER: u32 = -960789708i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const READ_IID_TERRAIN: u32 = -955526274i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const READ_IID_POLLUTION_SIM: u32 = -2022604308i32 as u32;
pub const READ_IID_BUDGET_SIM: u32 = 1735572771;
/// The tunables' instance key: its type/group and instance IDs, plus the interface ID that `GetResource` is called with.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xe948_2490 };
/// The property IDs of the tunables.
pub const PROP_MIN_ZONE_SIZE: u32 = 0xe948_25b2;
pub const PROP_MAX_ZONE_SIZE: u32 = 0xe948_25b3;
pub const PROP_ZONING_COST: u32 = 0xe948_25b4;
pub const PROP_DEZONING_COST: u32 = 0xe948_25b5;
pub const PROP_ZONE_TEXTURES: u32 = 0xe948_25b6;
pub const PROP_ZONE_DISPLAY_ALPHA: u32 = 0xe948_25b7;
pub const PROP_ZONE_DRAG_COLORS: u32 = 0xe948_25b8;
pub const PROP_MAX_SLOPE: u32 = 0xe948_25b9;
/// Part of the zone texture key used by `get_texture_for_zone`, its lower 32 bits.
pub const ZONE_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const ZONE_TEXTURE_GROUP: u32 = 0x1abe_787d;

/// Zone types cited by `PlaceZone`: 0 no zone, 14 landfill (`GetZoningCost` of the
/// LandfillDeveloperInterface), 12 accepts water, 15 no slope test.
const ZONE_NONE: i32 = 0;
const ZONE_12: i32 = 12;
const ZONE_LANDFILL: i32 = 14;
const ZONE_15: i32 = 15;

/// Whether cells may be given `zone` without placing it: no zone, the residential, commercial and industrial zones,
/// and plopped ground. Military, airport, seaport, spaceport and landfill need what zone placement does for them.
#[must_use]
pub const fn can_set_zone_in_place(zone: u8) -> bool {
    matches!(zone, 0..=9 | 15)
}

/// Whether cells of `zone` may lose it without placing the new one: airports, seaports and landfills keep their own
/// record of the cells they hold.
#[must_use]
pub const fn can_replace_zone_in_place(zone: u8) -> bool {
    !matches!(zone, 11 | 12 | 14)
}

/// A region over `bounds` with no cell marked.
fn empty_region(bounds: GridRect<i32>) -> CellRegion<i32> {
    let mut map = framework::landfill_zone::BoolCellMap::new(
        bounds.x2.wrapping_add(1).wrapping_sub(bounds.x1).cast_unsigned(),
        bounds.y2.wrapping_add(1).wrapping_sub(bounds.y1).cast_unsigned(),
        false,
    );
    CellRegion {
        bounds,
        unused_10: 0,
        width: map.size_x,
        height: map.size_z,
        row_word_count: map.words,
        rows: std::mem::take(&mut map.cells),
    }
}

/// Marks the city cell `(x, z)`, which lies within the region's bounds.
fn mark_cell(region: &mut CellRegion<i32>, x: i32, z: i32) {
    let ix = x.wrapping_sub(region.bounds.x1).cast_unsigned();
    let iz = z.wrapping_sub(region.bounds.y1).cast_unsigned();
    region.rows[ix as usize][(iz >> 5) as usize] |= 1u32 << (iz & 31);
}

/// Whether the zone manager's static setup has already run.
static STATIC_INITIALIZED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Two signed bytes: the zone type and the result. Ordering compares the result byte first, then the zone type; the fields are declared so the derived `Ord` gives that order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct ZoneDevelopmentResult {
    /// +1
    pub result: i8,
    /// +0
    pub zone: i8,
}

/// Record of a cell changed by `place_zone`: 6 bytes, the old zone type (u8) at offset 0, then x at offset 2 and z at offset 4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChangedZoneCellInfo {
    pub old_zone: u8,
    pub x: i16,
    pub z: i16,
}

/// The destination of a marked cell of `PlaceZone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellOutcome {
    /// Added to the list of changed cells.
    Add,
    /// Clears the marked bit for the cell from the region.
    Clear,
    /// The cell loop reports codes 5 and 2 through this variant.
    Fail(i32),
}

/// Plain-data scalars of the zone manager (`Copy`, so the `Cell` has no re-entrancy risk).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ZoneScalars {
    /// Whether Init has run.
    initialized: bool,
    /// Set when the object is read from a save. Init then does not zero the counts.
    loaded: bool,
    undeveloped_tile_count: i32,
    /// Read and written only when saving and loading.
    saved_count_13c: i32,
    abandoned_tile_count: i32,
    /// Read and written only when saving and loading.
    saved_count_144: i32,
    zone_display_alpha: u8,
    default_zone_display_alpha: u8,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ZoneScalars>();
};

impl ZoneScalars {
    fn initial() -> Self {
        ZoneScalars {
            initialized: false,
            loaded: false,
            undeveloped_tile_count: 0,
            saved_count_13c: 0,
            abandoned_tile_count: 0,
            saved_count_144: 0,
            zone_display_alpha: 255,
            default_zone_display_alpha: 0,
        }
    }
}

macro_rules! scalar_accessors {
    ($($f:ident : $t:ty => $get:ident, $set:ident;)*) => {
        impl ZoneManager {
            $(
                fn $get(&self) -> $t { self.st.get().$f }
                #[allow(dead_code)] // not every scalar is written outside load/init
                fn $set(&self, v: $t) {
                    let mut s = self.st.get();
                    s.$f = v;
                    self.st.set(s);
                }
            )*
        }
    };
}
scalar_accessors! {
    initialized: bool => s_initialized, set_s_initialized;
    loaded: bool => s_loaded, set_s_loaded;
    undeveloped_tile_count: i32 => s_undeveloped_tile_count, set_s_undeveloped_tile_count;
    abandoned_tile_count: i32 => s_abandoned_tile_count, set_s_abandoned_tile_count;
    saved_count_13c: i32 => s_saved_count_13c, set_s_saved_count_13c;
    saved_count_144: i32 => s_saved_count_144, set_s_saved_count_144;
    zone_display_alpha: u8 => s_zone_display_alpha, set_s_zone_display_alpha;
    default_zone_display_alpha: u8 => s_default_zone_display_alpha, set_s_default_zone_display_alpha;
}

/// The zone manager object. It exposes the base, message-target and serializable interfaces.
pub struct ZoneManager {
    /// Self handle: `init`/`shutdown` are interface methods the game calls through `&dyn` that hand the
    /// object to the message server (`as_target`), so no `Rc` reaches them (docs/ARCHITECTURE.md).
    pub me: Weak<Self>,
    /// Plain-data scalars (init/loaded flags, tile counts, display alphas).
    st: Cell<ZoneScalars>,
    /// Reference count. When the last reference is released, Shutdown runs
    /// ([`framework::refcount::COUNTED_CLASSES`]).
    pub ref_count: framework::refcount::RefCount,
    /// The message server.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The city.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The occupant manager.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The pollution simulator.
    pub pollution_sim: RefCell<Option<Rc<dyn PollutionSimulatorInterface>>>,
    /// The budget simulator.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The random source, constructed with seed -1. No function of the class draws from it.
    pub random: RefCell<Random>,
    /// The zone grid.
    pub zone_grid: RefCell<Option<Rc<dyn SimGridInterface<i8>>>>,
    /// Cells per zone type.
    pub zone_counts: RefCell<[i32; 16]>,
    /// Undeveloped cells per type.
    pub undeveloped_counts: RefCell<[i32; 16]>,
    /// Third vector per type (Init fills it with the total of cells).
    pub total_counts: RefCell<[i32; 16]>,
    /// Undeveloped tile count.
    /// Minimum size per type.
    pub min_zone_size: RefCell<[i32; 16]>,
    /// Maximum size per type.
    pub max_zone_size: RefCell<[i32; 16]>,
    /// Maximum slope per type (float; the original copies the bits as an int).
    pub max_slope: RefCell<[f32; 16]>,
    /// Zoning cost per type.
    pub zoning_cost: RefCell<[i64; 16]>,
    /// De-zoning cost per type.
    pub dezoning_cost: RefCell<[i64; 16]>,
    /// Texture instance per type.
    pub zone_textures: RefCell<[u32; 16]>,
    /// Drag color per type.
    pub zone_drag_colors: RefCell<[u32; 16]>,
    /// A map from development result to failure count (`GetDevelopmentFailureCount`).
    pub development_failures: RefCell<BTreeMap<ZoneDevelopmentResult, u32>>,
    /// The second map. Read and written only when saving and loading.
    pub development_results2: RefCell<BTreeMap<ZoneDevelopmentResult, u32>>,
}

impl ZoneManager {
    /// Builds the zone manager with its three interface views and zeroes the scalar fields,
    /// the first grouped block of fields and the second grouped block of fields.
    /// The random source is initialized with -1, the grid is null, alpha is 255, and both maps start empty.
    /// The per-type vectors and the trailing byte are left at their zero defaults.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            ms2: RefCell::new(None),
            city: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            terrain: RefCell::new(None),
            pollution_sim: RefCell::new(None),
            budget_sim: RefCell::new(None),
            random: RefCell::new(Random::new(u32::MAX)),
            zone_grid: RefCell::new(None),
            zone_counts: RefCell::new([0; 16]),
            undeveloped_counts: RefCell::new([0; 16]),
            total_counts: RefCell::new([0; 16]),
            st: Cell::new(ZoneScalars::initial()),
            min_zone_size: RefCell::new([0; 16]),
            max_zone_size: RefCell::new([0; 16]),
            max_slope: RefCell::new([0.0; 16]),
            zoning_cost: RefCell::new([0; 16]),
            dezoning_cost: RefCell::new([0; 16]),
            zone_textures: RefCell::new([0; 16]),
            zone_drag_colors: RefCell::new([0; 16]),
            development_failures: RefCell::new(BTreeMap::new()),
            development_results2: RefCell::new(BTreeMap::new()),
        })
    }

    fn rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4ZoneManager outside its Rc")
    }

    fn as_target(&self) -> TargetRef {
        self.rc() as TargetRef
    }

    fn ms2_of_sl() -> Rc<dyn MessageServer2Interface> {
        ctx().ms2()
    }

    /// Zeroes the two cost fields, then fetches the `TUNING_KEY` instance through `GetResource` on the resource manager with IID 0xa52160f5. If that instance is missing it returns early.
    /// The property holder is then obtained without a null check and passed to `apply_tunables`. The instance is released when the `Rc` is dropped at the end.
    pub fn read_simulator_tunable_values(&self) -> u64 {
        *self.zoning_cost.borrow_mut() = [0; 16];
        *self.dezoning_cost.borrow_mut() = [0; 16];
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM is null (the original does not check)");
        let Some(exemplar) = ::av_res::exemplar_cache::rm_get::<dyn ResExemplarInterface, _>(&*rm, &TUNING_KEY) else {
            return 0;
        };
        let holder = exemplar.as_isc_property_holder().expect("AsISCPropertyHolder null (the original does not test)");
        self.apply_tunables(&*holder);
        drop(holder);
        drop(exemplar);
        0
    }

    /// Each property that is present copies 16 values as sint32, float32, sint64 or uint32, depending on the field. The alpha is read as a u8 and also becomes the default.
    /// Only the first `min(count, 16)` values are read, so the rest keep their previous values and nothing past the vector is read.
    pub fn apply_tunables(&self, h: &dyn PropertyHolderInterface) {
        fn copy<T: Copy>(dst: &RefCell<[T; 16]>, src: &[T]) {
            let mut a = dst.borrow_mut();
            for (slot, &x) in a.iter_mut().zip(src) {
                *slot = x;
            }
        }
        if let Some(p) = h.get_property(PROP_MIN_ZONE_SIZE) {
            let v = p.get_property_value();
            copy(&self.min_zone_size, &v.sint32_values());
        }
        if let Some(p) = h.get_property(PROP_MAX_ZONE_SIZE) {
            let v = p.get_property_value();
            copy(&self.max_zone_size, &v.sint32_values());
        }
        if let Some(p) = h.get_property(PROP_MAX_SLOPE) {
            let v = p.get_property_value();
            copy(&self.max_slope, &v.float32_values());
        }
        if let Some(p) = h.get_property(PROP_ZONING_COST) {
            let v = p.get_property_value();
            copy(&self.zoning_cost, &v.sint64_values());
        }
        if let Some(p) = h.get_property(PROP_DEZONING_COST) {
            let v = p.get_property_value();
            copy(&self.dezoning_cost, &v.sint64_values());
        }
        if let Some(p) = h.get_property(PROP_ZONE_TEXTURES) {
            let v = p.get_property_value();
            copy(&self.zone_textures, &v.uint32_values());
        }
        let mut alpha = self.s_zone_display_alpha();
        if let Some(p) = h.get_property(PROP_ZONE_DISPLAY_ALPHA) {
            p.get_property_value().get_val_uint8(&mut alpha);
        }
        self.set_s_zone_display_alpha(alpha);
        self.set_s_default_zone_display_alpha(alpha);
        if let Some(p) = h.get_property(PROP_ZONE_DRAG_COLORS) {
            let v = p.get_property_value();
            copy(&self.zone_drag_colors, &v.uint32_values());
        }
    }

    /// Continues init after the tunables: acquires any still-missing services in order (city, occupant manager, terrain, pollution sim, budget sim).
    /// Registers the message target with the MS2 service for notification 0x99ef1142. Sets the counts when not loaded from a save, then creates the embedded zone grid (88 bytes, class ID 0x49b9e603), starting at count 1, initialized with tract size 1 and tract values 0.
    pub fn init_services_and_grid(&self) {
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = Some(ctx().occupant_manager());
        }
        if self.terrain.borrow().is_none() {
            *self.terrain.borrow_mut() = Some(ctx().terrain());
        }
        if self.pollution_sim.borrow().is_none() {
            *self.pollution_sim.borrow_mut() = Some(ctx().pollution_sim());
        }
        if self.budget_sim.borrow().is_none() {
            *self.budget_sim.borrow_mut() = Some(ctx().budget_sim());
        }
        if self.ms2.borrow().is_none() {
            let ms2 = Self::ms2_of_sl();
            *self.ms2.borrow_mut() = Some(ms2.clone());
            ms2.subscribe::<msg::OccupantInserted>(&self.as_target());
        }
        if !self.s_loaded() {
            let city = self.city.borrow().clone().expect("+0x30");
            let n = city.cell_count_x().wrapping_mul(city.cell_count_z());
            *self.zone_counts.borrow_mut() = [0; 16];
            *self.undeveloped_counts.borrow_mut() = [n; 16];
            *self.total_counts.borrow_mut() = [n; 16];
            self.zone_counts.borrow_mut()[0] = n;
            self.undeveloped_counts.borrow_mut()[0] = n;
            self.set_s_undeveloped_tile_count(n);
        }
        if self.zone_grid.borrow().is_none() {
            let g = SimGrid::<i8>::new();
            // The embedded grid starts with a reference count of 1. When its count drops to zero on release, the grid is shut down.
            framework::refcount::add_ref(&*g); // Takes an extra reference on the grid.
            SimGridInterface::init(&*g);
            let g: Rc<dyn SimGridInterface<i8>> = g;
            *self.zone_grid.borrow_mut() = Some(g.clone());
            g.set_tract_size(1);
            g.set_tract_values(0);
        }
    }

    fn grid(&self) -> Rc<dyn SimGridInterface<i8>> {
        self.zone_grid.borrow().clone().expect("zoneGrid null (the original does not test)")
    }

    /// Writes a map as its entry count (u32), then for each entry the zone type (i8), the result (i8) and the value (u32).
    fn write_map(s: &dyn OStream, m: &BTreeMap<ZoneDevelopmentResult, u32>) {
        s.set_uint32(m.len().trunc::<u32>());
        for (k, v) in m {
            s.set_sint8(k.zone);
            s.set_sint8(k.result);
            s.set_uint32(*v);
        }
    }

    /// Changes the zone of every cell of the rectangle (both corners included) without touching what stands on
    /// them: nothing is demolished, parcelled or charged. The per-zone cell counts follow, and one zone-change
    /// message is posted so that maps and simulators refresh.
    ///
    /// Returns `false`, changing nothing, when the rectangle is inverted or leaves the city, when `new_zone` fails
    /// [`can_set_zone_in_place`], or when a cell has a zone that fails [`can_replace_zone_in_place`].
    pub fn rezone_cells_in_place(&self, min_x: u32, min_z: u32, max_x: u32, max_z: u32, new_zone: u8) -> bool {
        let Some(grid) = self.zone_grid.borrow().clone() else { return false };
        if min_x > max_x || min_z > max_z || !can_set_zone_in_place(new_zone) {
            return false;
        }
        let mut changed: Vec<(u32, u32, usize)> = Vec::new();
        {
            let data = grid.get_grid_data();
            if max_x as usize >= data.len() || data.iter().any(|column| max_z as usize >= column.len()) {
                return false;
            }
            for x in min_x..=max_x {
                for z in min_z..=max_z {
                    // A value outside the table counts as no zone, as in zone placement.
                    let old = u8::try_from(data[x as usize][z as usize].get()).ok().filter(|&v| v <= 15).unwrap_or(0);
                    if !can_replace_zone_in_place(old) {
                        return false;
                    }
                    if old != new_zone {
                        changed.push((x, z, usize::from(old)));
                    }
                }
            }
            let mut counts = self.zone_counts.borrow_mut();
            for &(x, z, old) in &changed {
                data[x as usize][z as usize].set(new_zone.cast_signed());
                counts[old] = counts[old].wrapping_sub(1);
                counts[usize::from(new_zone)] = counts[usize::from(new_zone)].wrapping_add(1);
            }
        }
        if !changed.is_empty() {
            let bounds = GridRect {
                x1: min_x.cast_signed(),
                y1: min_z.cast_signed(),
                x2: max_x.cast_signed(),
                y2: max_z.cast_signed(),
            };
            let mut region = empty_region(bounds);
            for (x, z, _) in changed {
                mark_cell(&mut region, x.cast_signed(), z.cast_signed());
            }
            // The message names no zone: a zone number would make the power line tool move the poles of the
            // rectangle. The other receivers read the grid.
            self.post_zone_change(region, ZONE_NONE, false);
        }
        true
    }

    /// Posts the zone-change message for the marked cells of `region`.
    fn post_zone_change(&self, region: CellRegion<i32>, zone_type: i32, privileged: bool) {
        let Some(ms2) = self.ms2.borrow().clone() else { return };
        let msg = Message2ZoneChange::new();
        msg.set_type(MSG_ZONE_CHANGE);
        let me = self.rc();
        msg.set_data(1, Rc::as_ptr(&me).cast::<()>() as u64);
        msg.set_unknown(Some(
            framework::concrete_slot::published::<dyn av_iface::ZoneManagerInterface>(me) as Rc<dyn Object>
        ));
        msg.set_region(region);
        msg.set_data(3, i64::from(zone_type).cast_unsigned());
        msg.set_data(4, u64::from(privileged));
        let m: MessageRef = msg;
        ms2.message_post(&m, false);
    }

    /// The body of `place_zone`; see the trait method's documentation.
    #[allow(clippy::too_many_arguments)]
    fn place_zone_impl(
        &self,
        region: &mut CellRegion<i32>,
        zone_type: i32,
        charge: bool,
        free: bool,
        privileged: bool,
        skip_size_check: bool,
        whole_lots_only: bool,
        cost_out: Option<&mut i64>,
        result_out: Option<&mut i32>,
        lots_out: Option<&mut BTreeSet<ByAddress<Rc<dyn LotInterface>>>>,
    ) -> bool {
        let budget = self.budget_sim.borrow().clone().expect("+0x50 (the original does not test)");
        let funds = budget.get_total_funds();
        let mut cells: Vec<ChangedZoneCellInfo> = Vec::new();
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        let dx = region.bounds.x2.wrapping_sub(region.bounds.x1);
        let dz = region.bounds.y2.wrapping_sub(region.bounds.y1);
        let zt = if zone_type.cast_unsigned() > 15 { 0 } else { zone_type };
        let (mut cost, mut code, mut ok) = (0i64, 0i32, true);
        // Without the fifth argument, the minimum (code 3) and maximum (code 4) sizes are used and the cost is 0.
        let mut run_loop = true;
        if !skip_size_check {
            let min = self.min_zone_size.borrow()[zt.wrap::<usize>()];
            let max = self.max_zone_size.borrow()[zt.wrap::<usize>()];
            if dx.wrapping_add(1) < min || dz.wrapping_add(1) < min {
                (code, ok, run_loop) = (3, false, false);
            } else if dx >= max || dz >= max {
                (code, ok, run_loop) = (4, false, false);
            }
        }
        if run_loop {
            (cost, code, ok) = self.place_zone_cells(region, zt, privileged, whole_lots_only, &mut cells, &mut lots);
        }
        // Costs of lots to demolish are summed in. Demolition is requested with `demolish_lots(false, …, 1)`.
        let privilege = Demolition_PrivilegeType(u64::from(privileged));
        if !lots.is_empty() {
            let mut c: i64 = 0;
            let dem = ctx().demolition();
            dem.demolish_lots(false, &lots, privilege, 1, false, None, Some(&mut c), None);
            cost = cost.wrapping_add(c);
        }
        if let Some(set) = lots_out {
            for l in &lots {
                set.insert(ByAddress(l.clone()));
            }
        }
        if zt == ZONE_LANDFILL {
            let city = self.city.borrow().clone().expect("+0x30");
            let lf = city.get_landfill_developer().expect("GetLandfillDeveloper (the original does not test)");
            // `get_zoning_cost` returns an unsigned value, which is added to the running cost with wrapping arithmetic.
            cost = cost.wrapping_add(i64::from(lf.get_zoning_cost(region).cast_unsigned()));
        }
        if free {
            cost = 0;
        } else if cost > funds {
            (code, ok) = (1, false);
        }
        if ok && charge {
            if !budget.withdraw_funds(cost) {
                (code, ok) = (1, false);
            } else if !cells.is_empty() {
                self.commit_zone_change(region, zt, privileged, &cells, &lots);
            }
        }
        if let Some(c) = cost_out {
            *c = cost;
        }
        if let Some(r) = result_out {
            *r = code;
        }
        ok
    }

    /// Loops over the cells of the zone rectangle: x from x1 to x2, z from y1 to y2, visiting only cells whose bit is set in the region.
    /// Returns (cost, code, ok). If x1 > x2 the result is (0, 0, true).
    fn place_zone_cells(
        &self,
        region: &mut CellRegion<i32>,
        zt: i32,
        privileged: bool,
        whole_lots_only: bool,
        cells: &mut Vec<ChangedZoneCellInfo>,
        lots: &mut Vec<Rc<dyn LotInterface>>,
    ) -> (i64, i32, bool) {
        let bds = ctx().building_development_sim();
        // Looks up the lot developer and discards the result.
        let _ = bds.get_lot_developer();
        let lot_mgr = ctx().lot_manager();
        let city = self.city.borrow().clone().expect("+0x30");
        let tnm = city.get_traffic_network().expect("GetTrafficNetwork (the original does not test)");
        let grid = self.grid();
        let data = grid.get_grid_data();
        let terrain = self.terrain.borrow().clone().expect("+0x40");
        let occ_mgr = self.occupant_manager.borrow().clone().expect("+0x38");
        let mut x = region.bounds.x1;
        if x > region.bounds.x2 {
            return (0, 0, true);
        }
        let mut cost: i64 = 0;
        loop {
            let mut z = region.bounds.y1;
            if z <= region.bounds.y2 {
                loop {
                    let ix = x.wrapping_sub(region.bounds.x1).cast_unsigned();
                    let iz = z.wrapping_sub(region.bounds.y1).cast_unsigned();
                    let marked = region.width > ix
                        && region.height > iz
                        && (region.rows[ix as usize][(iz >> 5) as usize] >> (iz & 31)) & 1 != 0;
                    if marked {
                        let cur = i32::from(data[x.wrap::<usize>()][z.wrap::<usize>()].get());
                        let cur = if cur.cast_unsigned() > 15 { 0 } else { cur };
                        let (out, extra) = self.place_zone_cell(
                            region,
                            x,
                            z,
                            zt,
                            privileged,
                            whole_lots_only,
                            &*tnm,
                            &*terrain,
                            &*occ_mgr,
                            &*lot_mgr,
                            &*bds,
                            lots,
                        );
                        // The network demolition cost is added before the cell's destination is determined.
                        cost = cost.wrapping_add(extra);
                        match out {
                            CellOutcome::Add => {
                                cells.push(ChangedZoneCellInfo {
                                    old_zone: cur.trunc::<u8>(),
                                    x: x.trunc::<i16>(),
                                    z: z.trunc::<i16>(),
                                });
                                if zt != cur {
                                    cost = cost
                                        .wrapping_add(self.dezoning_cost.borrow()[cur.wrap::<usize>()])
                                        .wrapping_add(self.zoning_cost.borrow()[zt.wrap::<usize>()]);
                                }
                            }
                            CellOutcome::Clear => {
                                region.rows[ix as usize][(iz >> 5) as usize] &= !(1u32 << (iz & 31));
                            }
                            CellOutcome::Fail(c) => return (cost, c, false),
                        }
                    }
                    if z >= region.bounds.y2 {
                        break;
                    }
                    z += 1;
                }
            }
            if x >= region.bounds.x2 {
                break;
            }
            x += 1;
        }
        (cost, 0, true)
    }

    /// Handles one marked cell of `place_zone`. Returns the destination and the network demolition cost that is added in.
    #[allow(clippy::too_many_arguments)]
    fn place_zone_cell(
        &self,
        region: &CellRegion<i32>,
        x: i32,
        z: i32,
        zt: i32,
        privileged: bool,
        whole_lots_only: bool,
        tnm: &dyn TrafficNetworkMapInterface,
        terrain: &dyn TerrainInterface,
        occ_mgr: &dyn OccupantManagerInterface,
        lot_mgr: &dyn LotManager,
        bds: &dyn BuildingDevelopmentSimulatorInterface,
        lots: &mut Vec<Rc<dyn LotInterface>>,
    ) -> (CellOutcome, i64) {
        let mut extra: i64 = 0;
        // Looks up the network occupant at the cell by type mask. It is only taken if it has flag 1 set.
        let net = tnm.find_network_occupant_of_type(x, z, NETWORK_TYPE_MASK, true);
        if let Some(n) = &net {
            let flag = n.as_occupant().expect("AsOccupant (the original does not test)").is_flag_set(1);
            if zt != ZONE_LANDFILL && flag {
                if zt != ZONE_NONE {
                    return (CellOutcome::Clear, 0);
                }
                // Checks whether the network is of type 3 and, if so, gets its cost of demolition.
                if n.is_of_type(NetworkManager_eNetworkType(3)) {
                    extra = n.get_cost_of_demolition();
                }
            }
        }
        // Tests whether the cell has water.
        if terrain.cell_has_water(x.cast_unsigned(), z.cast_unsigned()) && zt != ZONE_NONE && zt != ZONE_12 {
            return (if zt == ZONE_LANDFILL { CellOutcome::Fail(2) } else { CellOutcome::Clear }, extra);
        }
        // When privileged, the area slope is compared against a limit.
        if privileged && zt != ZONE_NONE && zt != ZONE_15 {
            let ld = bds.get_lot_developer().expect("GetLotDeveloper (the original does not test)");
            let r = GridRect { x1: x, y1: z, x2: x, y2: z };
            if ld.get_area_slope(&r, true) > self.max_slope.borrow()[zt.wrap::<usize>()] {
                return (CellOutcome::Clear, extra);
            }
        }
        // Looks up the lot at the cell, passing `false` as the flag.
        let Some(lot) = lot_mgr.get_lot(x, z, false) else {
            // Finds the cell's first occupant of the `place_zone` type, and checks whether it can be removed with mode 2.
            let mut occ: Option<Rc<dyn OccupantInterface>> = None;
            if occ_mgr.get_first_occupant_by_standard_city_cell(&mut occ, x, z, OCCUPANT_TYPE_PLACEZONE) {
                let o = occ.expect("GetFirstOccupantByStandardCityCell true without occupant");
                return (if o.can_remove(2) { CellOutcome::Add } else { CellOutcome::Fail(5) }, extra);
            }
            let blocked = zt == ZONE_LANDFILL && net.is_some();
            return (if blocked { CellOutcome::Fail(5) } else { CellOutcome::Add }, extra);
        };
        if whole_lots_only {
            // The occupant's bounding rectangle must fit inside the region.
            let mut r = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut r);
            let b = &region.bounds;
            if !(r.x1 >= b.x1 && r.x2 <= b.x2 && r.y1 >= b.y1 && r.y2 <= b.y2) {
                return (if zt == ZONE_LANDFILL { CellOutcome::Fail(5) } else { CellOutcome::Clear }, extra);
            }
        }
        // Reads the lot's zone type and masks it with 0x9800 (zone types 11, 12 and 15).
        let lz = lot.get_zone_type();
        if lz.cast_unsigned() <= 15 && (0x9800u32 >> lz) & 1 != 0 {
            return (if zt == ZONE_LANDFILL { CellOutcome::Fail(5) } else { CellOutcome::Clear }, extra);
        }
        // Fetches the lot's configuration and checks it against the zone type; if there is no configuration, the cell is added with no further checks.
        let Some(cfg) = lot.get_lot_configuration() else { return (CellOutcome::Add, extra) };
        let compatible = cfg.is_compatible_with_zone_type(zt);
        if zt != ZONE_NONE && compatible {
            return (CellOutcome::Add, extra);
        }
        // Gets the lot's building. With privilege, it also checks the occupant and whether that occupant can be removed.
        if let Some(b) = lot.get_building()
            && privileged
            && !b.as_occupant().can_remove(2)
        {
            return (CellOutcome::Clear, extra);
        }
        // The lot is added to the list only if it is not already there (compared by pointer identity).
        let p = Rc::as_ptr(&lot).cast::<()>();
        if !lots.iter().any(|l| Rc::as_ptr(l).cast::<()>() == p) {
            lots.push(lot);
        }
        (CellOutcome::Add, extra)
    }

    /// When funds are withdrawn and there are cells, the zone change is committed: a new region is built as a copy of the rectangle with an empty bool cell map, each marked cell is recorded in it, the zone type is written to the grid and the counts are updated.
    /// Lots are then demolished (flag 0x2000), parcellization runs, and the zone-change message is posted.
    fn commit_zone_change(
        &self,
        region: &CellRegion<i32>,
        zt: i32,
        privileged: bool,
        cells: &[ChangedZoneCellInfo],
        lots: &[Rc<dyn LotInterface>],
    ) {
        let mut nr = empty_region(region.bounds);
        let grid = self.grid();
        let data = grid.get_grid_data();
        for c in cells {
            mark_cell(&mut nr, i32::from(c.x), i32::from(c.z));
            {
                data[c.x.wrap::<usize>()][c.z.wrap::<usize>()].set(zt.trunc::<i8>());
            }
            let mut counts = self.zone_counts.borrow_mut();
            counts[c.old_zone as usize] = counts[c.old_zone as usize].wrapping_sub(1);
            counts[zt.wrap::<usize>()] = counts[zt.wrap::<usize>()].wrapping_add(1);
        }
        let privilege = Demolition_PrivilegeType(u64::from(privileged));
        let dem = ctx().demolition();
        dem.demolish_lots(true, lots, privilege, 0x2000, false, None, None, None);
        let zd = ctx().zone_developer();
        zd.do_parcellization(&nr, ZoneManager_ZoneType(zt.cast_unsigned()), privileged);
        self.post_zone_change(nr, zt, privileged);
    }
}

// Lets the host reach the concrete manager for `rezone_cells_in_place`.
framework::role_slot!(ZoneManager);

impl Drop for ZoneManager {
    /// Dropping the manager simply drops its two maps.
    fn drop(&mut self) {
        self.development_failures.get_mut().clear();
        self.development_results2.get_mut().clear();
    }
}

impl Object for ZoneManager {
    // Interface query: the serializable, message-target and manager interfaces resolve to this object; all others return nothing. The typed query does not add a reference, since the Rc already holds one.
    // Adding a reference increments the count. Releasing decrements it while it is above 1; at 1 it shuts the manager down, and the Rc frees the object, returning 0.
    framework::interfaces! { ZoneManager [ref_count => ZoneManagerInterface::shutdown] {
        dyn Serializable,
        dyn MessageTarget2Interface,
        dyn Object,
        dyn ZoneManagerInterface,
    } }
}

impl ZoneManagerInterface for ZoneManager {
    /// Initialises the manager once. If already initialised, returns true. Otherwise marks static initialisation done, reads the tunable values, initialises the services and grid, and sets the init flag to 1.
    fn init(&self) -> bool {
        if self.s_initialized() {
            return true;
        }
        STATIC_INITIALIZED.store(true, std::sync::atomic::Ordering::Relaxed);
        self.read_simulator_tunable_values();
        self.init_services_and_grid();
        self.set_s_initialized(true);
        true
    }

    /// Shuts the manager down. Without prior initialisation, returns true. Otherwise clears the init flag, removes the zone-manager notification, and releases the budget, pollution, terrain, city and occupant services in that order. The grid is then shut down.
    /// Always returns true.
    fn shutdown(&self) -> bool {
        if !self.s_initialized() {
            return true;
        }
        self.set_s_initialized(false);
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            ms2.unsubscribe::<msg::OccupantInserted>(&self.as_target());
        }
        self.budget_sim.borrow_mut().take();
        self.pollution_sim.borrow_mut().take();
        self.terrain.borrow_mut().take();
        self.city.borrow_mut().take();
        self.occupant_manager.borrow_mut().take();
        let g = self.zone_grid.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        true
    }

    /// Returns the zone grid.
    fn get_zone_grid(&self) -> Option<Rc<dyn SimGridInterface<i8>>> {
        self.zone_grid.borrow().clone()
    }

    /// Returns the zone count for the given zone type.
    fn get_zone_count(&self, zone_type: i32) -> i32 {
        self.zone_counts.borrow()[zone_type.wrap::<usize>()]
    }

    /// Returns the total undeveloped tile count.
    fn get_undeveloped_tile_count(&self) -> i32 {
        self.s_undeveloped_tile_count()
    }

    /// Returns the undeveloped tile count for the given zone type.
    fn get_undeveloped_tile_count_2(&self, zone_type: i32) -> i32 {
        self.undeveloped_counts.borrow()[zone_type.wrap::<usize>()]
    }

    /// Returns the development failure count for a zone type and result. Valid only when the type is at most 15 and the result is at most 18 (signed); the map lookup inserts 0 for missing keys. Otherwise returns 0.
    fn get_development_failure_count(&self, zone_type: i32, result_code: i32) -> i32 {
        if zone_type <= 15 && result_code <= 18 {
            let k = ZoneDevelopmentResult { zone: zone_type.trunc::<i8>(), result: result_code.trunc::<i8>() };
            return (*self.development_failures.borrow_mut().entry(k).or_insert(0)).cast_signed();
        }
        0
    }

    /// Returns the total abandoned tile count.
    fn get_abandoned_tile_count(&self) -> i32 {
        self.s_abandoned_tile_count()
    }

    /// Places a zone over the region. Flags: charge (withdraws funds), free (no cost), privilege (allows slope, occupant removal, lot demolition and parcellization), skip size checks, and only whole lots.
    /// Return codes: 0 ok, 1 insufficient funds, 2 landfill on water, 3 too small, 4 too large, 5 blocked. Cells that are refused are removed from the region.
    fn place_zone(
        &self,
        out_cell_region: &mut CellRegion<i32>,
        zone_type: i32,
        charge_funds: bool,
        free_of_cost: bool,
        allow_privilege: bool,
        skip_size_checks: bool,
        whole_lots_only: bool,
        out_funds_charged: Option<&mut i64>,
        out_return_code: Option<&mut i32>,
        out_removed_lots: Option<&mut BTreeSet<ByAddress<Rc<dyn LotInterface>>>>,
    ) -> bool {
        self.place_zone_impl(
            out_cell_region,
            zone_type,
            charge_funds,
            free_of_cost,
            allow_privilege,
            skip_size_checks,
            whole_lots_only,
            out_funds_charged,
            out_return_code,
            out_removed_lots,
        )
    }

    /// Returns the zone type at the cell, read as a signed byte from the grid data.
    fn get_zone_type(&self, x: i32, y: i32) -> i32 {
        let grid = self.grid();
        let data = grid.get_grid_data();
        i32::from(data[x.wrap::<usize>()][y.wrap::<usize>()].get())
    }

    /// Returns true for zone types 0 to 16 whose bit is set in the mask 1022. Negative inputs return false.
    fn is_rci_zone(&self, rci_zone: i32) -> bool {
        if rci_zone.cast_unsigned() <= 16 {
            return (1022u32 >> (rci_zone.cast_unsigned() & 31)) & 1 != 0;
        }
        false
    }

    /// For zone types 0 to 15, writes that type's fixed texture group and instance IDs into the key and returns true. Otherwise returns false.
    fn get_texture_for_zone(&self, zone_type: i32, out_key: &mut PersistResourceKey) -> bool {
        if zone_type.cast_unsigned() <= 15 {
            out_key.type_id = ZONE_TEXTURE_TYPE;
            out_key.group_id = ZONE_TEXTURE_GROUP;
            out_key.instance_id = self.zone_textures.borrow()[zone_type.wrap::<usize>()];
            return true;
        }
        false
    }

    /// Returns the drag colour for the given zone type.
    fn get_zone_drag_color(&self, zone_type: i32) -> i32 {
        self.zone_drag_colors.borrow()[zone_type.wrap::<usize>()].cast_signed()
    }

    /// Returns the current zone display alpha.
    fn get_zone_display_alpha(&self) -> i32 {
        i32::from(self.s_zone_display_alpha())
    }

    /// Returns the default zone display alpha.
    fn get_default_zone_display_alpha(&self) -> i32 {
        i32::from(self.s_default_zone_display_alpha())
    }

    /// Stores the zone display alpha. Then walks every lot in the city, and for each lot in the empty state (state 1) sets its empty-lot base texture through its developer. Lots are gathered over the whole city grid, from cell (0,0) to the city's cell count in X and Z.
    fn set_zone_display_alpha(&self, alpha: u8) {
        if self.s_zone_display_alpha() == alpha {
            return;
        }
        self.set_s_zone_display_alpha(alpha);
        let bds = ctx().building_development_sim();
        let ld = bds.get_lot_developer();
        let lot_mgr = ctx().lot_manager();
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
        lot_mgr.get_lots_in_cell_rect(&mut lots, 0, 0, cx, cz, false);
        for lot in &lots {
            if lot.get_state() == Lot_HabitationState(1) {
                ld.as_ref()
                    .expect("GetLotDeveloper (the original does not test)")
                    .set_empty_lot_base_texture(Some(lot));
            }
        }
    }

    /// Returns the minimum zone size for the given zone type.
    fn get_min_zone_size(&self, zone_type: i32) -> i32 {
        self.min_zone_size.borrow()[zone_type.wrap::<usize>()]
    }

    /// Returns the maximum zone size for the given zone type.
    fn get_max_zone_size(&self, zone_type: i32) -> i32 {
        self.max_zone_size.borrow()[zone_type.wrap::<usize>()]
    }
}

impl ZoneManager {
    /// Reads the state; the loaded flag is set first, even when the read then fails (kept quirk).
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        self.set_s_loaded(true);
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version != 1 {
            return Err(::av_lib::load_save_help::LoadError::UnsupportedVersion {
                expected: 1,
                got: u32::from(version),
            });
        }
        let g: Option<Rc<dyn SimGridInterface<i8>>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.zone_grid.borrow_mut() = g;
        for a in [&self.zone_counts, &self.undeveloped_counts, &self.total_counts] {
            for v in a.borrow_mut().iter_mut() {
                s.get_sint32(v);
            }
        }
        let mut z = self.st.get();
        for v in
            [&mut z.undeveloped_tile_count, &mut z.saved_count_13c, &mut z.abandoned_tile_count, &mut z.saved_count_144]
        {
            s.get_sint32(v);
        }
        self.st.set(z);
        for a in [&self.min_zone_size, &self.max_zone_size] {
            for v in a.borrow_mut().iter_mut() {
                s.get_sint32(v);
            }
        }
        for a in [&self.zoning_cost, &self.dezoning_cost] {
            for v in a.borrow_mut().iter_mut() {
                s.get_sint64(v);
            }
        }
        for a in [&self.zone_textures, &self.zone_drag_colors] {
            for v in a.borrow_mut().iter_mut() {
                s.get_uint32(v);
            }
        }
        let mut alpha = self.s_zone_display_alpha();
        s.get_uint8(&mut alpha);
        self.set_s_zone_display_alpha(alpha);
        // Original locals: l84 (count 1), l56 (key 1 / value 2), l60 (value 1 / count 2),
        // l50 (key 2).
        let mut l84: u32 = 0;
        let mut l56: [i8; 4] = [0; 4];
        let mut l60: u32 = 0;
        let mut l50: [i8; 2] = [0; 2];
        s.get_uint32(&mut l84);
        {
            let mut m = self.development_failures.borrow_mut();
            m.clear();
            let mut i: u32 = 0;
            while i < l84 {
                s.get_sint8(&mut l56[0]);
                s.get_sint8(&mut l56[1]);
                s.get_uint32(&mut l60);
                m.entry(ZoneDevelopmentResult { zone: l56[0], result: l56[1] }).or_insert(l60);
                i += 1;
            }
        }
        s.get_uint32(&mut l60);
        {
            let mut m = self.development_results2.borrow_mut();
            m.clear();
            let mut i: u32 = 0;
            while i < l60 {
                s.get_sint8(&mut l50[0]);
                s.get_sint8(&mut l50[1]);
                let mut v = u32::from_le_bytes(l56.map(i8::cast_unsigned));
                s.get_uint32(&mut v);
                l56 = v.to_le_bytes().map(u8::cast_signed);
                m.entry(ZoneDevelopmentResult { zone: l50[0], result: l50[1] }).or_insert(v);
                i += 1;
            }
        }
        let city: Option<Rc<dyn CityInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.city.borrow_mut() = city;
        let om: Option<Rc<dyn OccupantManagerInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.occupant_manager.borrow_mut() = om;
        let t: Option<Rc<dyn TerrainInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.terrain.borrow_mut() = t;
        let p: Option<Rc<dyn PollutionSimulatorInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.pollution_sim.borrow_mut() = p;
        let b: Option<Rc<dyn BudgetSimulatorInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.budget_sim.borrow_mut() = b;
        if s.get_error() { Err(::av_lib::load_save_help::LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for ZoneManager {
    /// Writes the state in order: version 1, the grid, the three count arrays, the four integer fields, minimum and maximum sizes, costs, textures and colours, the alpha, the two maps, and the five services.
    /// Returns true if no write error occurred.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let g = self.zone_grid.borrow().clone();
        write_serializable_rc(s, g.as_ref());
        for a in [&self.zone_counts, &self.undeveloped_counts, &self.total_counts] {
            for v in *a.borrow() {
                s.set_sint32(v);
            }
        }
        s.set_sint32(self.s_undeveloped_tile_count());
        s.set_sint32(self.s_saved_count_13c());
        s.set_sint32(self.s_abandoned_tile_count());
        s.set_sint32(self.s_saved_count_144());
        for a in [&self.min_zone_size, &self.max_zone_size] {
            for v in *a.borrow() {
                s.set_sint32(v);
            }
        }
        for a in [&self.zoning_cost, &self.dezoning_cost] {
            for v in *a.borrow() {
                s.set_sint64(v);
            }
        }
        for a in [&self.zone_textures, &self.zone_drag_colors] {
            for v in *a.borrow() {
                s.set_uint32(v);
            }
        }
        s.set_uint8(self.s_zone_display_alpha());
        Self::write_map(s, &self.development_failures.borrow());
        Self::write_map(s, &self.development_results2.borrow());
        let city = self.city.borrow().clone();
        write_serializable_rc(s, city.as_ref());
        let om = self.occupant_manager.borrow().clone();
        write_serializable_rc(s, om.as_ref());
        let t = self.terrain.borrow().clone();
        write_serializable_rc(s, t.as_ref());
        let p = self.pollution_sim.borrow().clone();
        write_serializable_rc(s, p.as_ref());
        let b = self.budget_sim.borrow().clone();
        write_serializable_rc(s, b.as_ref());
        !s.get_error()
    }

    /// Reads the state. Sets an internal flag to 1, then checks the version; any version other than 1 returns false.
    /// Reads the grid, then the fields in the same order as write, the two maps (cleared first, with each entry added only if its key is absent) and the five services. Returns true if no read error occurred.
    /// Locals shared while reading the maps start at 0, so they are well defined even when a read fails.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }
    framework::gzclsid! {
        /// Returns the zone manager's class identifier.
        return CLSID_ZONE_MANAGER
    }
}

/// The OccupantInterface of a message (`GetVoid1`), as in `aura_simulator.rs`: its `Object`
/// slot queried for OccupantInterface.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

impl MessageTarget2Interface for ZoneManager {
    /// Handles the zone notification from a network occupant. When the message data matches and the occupant has none of the listed network flags, its bounding area becomes a full region passed to `place_zone` as a charged, non-free, non-privileged, whole-lot placement of type 0 without size checks.
    /// Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        if msg.get_type() != MSG_OCCUPANT_INSERTED {
            return true;
        }
        let occ = msg_occupant(msg);
        if <msg::OccupantInserted as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().occupant_type
            != MSG_DATA3_NETWORK
        {
            return true;
        }
        let Some(occ) = occ else { return true };
        let Some(net) = occ.as_network_occupant() else {
            return true;
        };
        let keep = net.has_any_network_flag(NETWORK_FLAGS_KEEP_ZONE);
        if keep {
            return true;
        }
        let mut r = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut r);
        let w = r.x2.wrapping_add(1).wrapping_sub(r.x1).cast_unsigned();
        let h = r.y2.wrapping_add(1).wrapping_sub(r.y1).cast_unsigned();
        // Words per row for a row of h cells, at 32 cells per word, rounded up.
        let words = (h >> 5) + 1 - u32::from(h & 0x1f < 1);
        let mut region = CellRegion::<i32> {
            bounds: r,
            unused_10: 0,
            width: w,
            height: h,
            row_word_count: words,
            rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
        };
        ZoneManagerInterface::place_zone(self, &mut region, 0, true, true, false, true, true, None, None, None);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Message2ZoneChange

/// Zone-change message: a standard message that owns the region it carries. The payload slot holds only a reference to the region.
pub struct Message2ZoneChange {
    pub base: Rc<StandardMessage>,
}

impl Message2ZoneChange {
    /// Creates a new zone-change message, shared through an Rc.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: StandardMessage::new() })
    }

    /// Stores the region in the message's payload slot as a region holder, which receivers read as typed.
    pub fn set_region(&self, r: CellRegion<i32>) {
        let holder: Rc<dyn Object> = framework::concrete_slot::published::<dyn av_iface::CellRegionHolderInterface>(
            av_iface::CellRegionHolder::new(r),
        );
        self.base.set_void_object(2, Some(holder));
    }

    /// Returns the region held in the payload slot, if any.
    pub fn region(&self) -> Option<Rc<dyn av_iface::CellRegionHolderInterface>> {
        framework::message2::take_void_object::<dyn av_iface::CellRegionHolderInterface>(&*self.base, 2)
    }
}

/// Dropping the message drops the region (its rows, vector and object) together with the payload, then the base message's fields.
impl Message2 for Message2ZoneChange {
    framework::delegate! { to self.base;
        fn get_type(&self) -> u32;
        fn set_type(&self, t: u32);
        fn get_has_data(&self, n: usize) -> bool;
        fn get_data(&self, n: usize) -> u64;
        fn set_data(&self, n: usize, v: u64);
        fn get_string(&self) -> Option<String>;
        fn set_string(&self, s: Option<String>);
        fn get_unknown(&self) -> Option<Rc<dyn Object>>;
        fn set_unknown(&self, u: Option<Rc<dyn Object>>);
        fn set_void_object(&self, n: usize, o: Option<Rc<dyn Object>>);
        fn get_void_object(&self, n: usize) -> Option<Rc<dyn Object>>;
    }
}

/// Why [`ZoneManager::adopt_zone_cells`] refused a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptZoneError {
    /// The manager has no zone grid yet.
    NoGrid,
    /// The cell slice does not hold `src_w * src_h` values.
    SizeMismatch,
    /// The block does not fit inside the zone grid at the requested offset.
    OutOfBounds,
}

impl ZoneManager {
    /// Copies a block of zone cells from another city into this city's zone grid at `(dx, dz)` and recounts the zones.
    ///
    /// `src_zones` holds `src_w * src_h` values with the x coordinate major: the cell `(x, z)` of the block is
    /// `src_zones[x * src_h + z]`. Nothing is written when the block does not fit. A value outside `0..=15` counts as
    /// no zone, as everywhere else.
    ///
    /// After the copy every tally is rebuilt from the whole grid. The per-type zone counts are the number of cells of
    /// each type; the other tallies take the values `Init` gives a new city of this size (every cell is still
    /// undeveloped, because the lots are adopted separately).
    pub fn adopt_zone_cells(
        &self,
        dx: usize,
        dz: usize,
        src_w: usize,
        src_h: usize,
        src_zones: &[i8],
    ) -> Result<(), AdoptZoneError> {
        let grid = self.zone_grid.borrow().clone().ok_or(AdoptZoneError::NoGrid)?;
        if src_w.checked_mul(src_h) != Some(src_zones.len()) {
            return Err(AdoptZoneError::SizeMismatch);
        }
        let data = grid.get_grid_data();
        let width = data.len();
        let height = data.first().map_or(0, Vec::len);
        let fits = dx.checked_add(src_w).is_some_and(|end| end <= width)
            && dz.checked_add(src_h).is_some_and(|end| end <= height);
        if !fits {
            return Err(AdoptZoneError::OutOfBounds);
        }
        for x in 0..src_w {
            for z in 0..src_h {
                data[dx + x][dz + z].set(src_zones[x * src_h + z]);
            }
        }
        let mut counts = [0i32; 16];
        for column in data.iter() {
            for cell in column {
                let zone = u8::try_from(cell.get()).ok().filter(|&v| v <= 15).unwrap_or(0);
                counts[usize::from(zone)] += 1;
            }
        }
        let n = i32::try_from(width * height).unwrap_or(i32::MAX);
        *self.zone_counts.borrow_mut() = counts;
        *self.undeveloped_counts.borrow_mut() = [n; 16];
        *self.total_counts.borrow_mut() = [n; 16];
        self.set_s_undeveloped_tile_count(n);
        Ok(())
    }
}

#[cfg(test)]
mod tests_adopt;
#[cfg(test)]
mod tests_persist;
#[cfg(test)]
mod tests_rezone;
#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod scalar_state_tests {
    use super::*;

    #[test]
    fn zone_scalars_are_send_sync_with_boot_alpha() {
        fn ok<T: Send + Sync>() {}
        ok::<ZoneScalars>();
        let z = ZoneScalars::initial();
        assert_eq!(
            (z.zone_display_alpha, z.default_zone_display_alpha, z.initialized, z.loaded),
            (255, 0, false, false)
        );
    }

    #[test]
    fn setters_keep_other_scalars() {
        let m = ZoneManager::new();
        m.set_s_undeveloped_tile_count(5);
        m.set_s_zone_display_alpha(9);
        assert_eq!((m.s_undeveloped_tile_count(), m.s_zone_display_alpha(), m.s_abandoned_tile_count()), (5, 9, 0));
    }
}
