//! The "underground" view (pipes and subway) makes the surface networks translucent. On entry it walks all the cells of the city and marks each eligible network occupant (network flag 0x4000, SetTranslucency(true, 64), occupant message 0x99ef1145), keeps them in a list, and subscribes to the inserted-occupant message (0x99ef1142). On exit it undoes the subscription and clears the flag 0x4000 on each.
//! The pipe and subway views add nothing beyond this view, so they are the same type.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Querying this ID returns the custom-view interface subobject at offset 0x10.
pub const IID_CUSTOM_VIEW_UNDERGROUND: u32 = 0x8a175d6b;
/// Querying this ID returns the message-target subobject at offset 0x18.
pub const IID_IGZ_MESSAGE_TARGET2_UNDERGROUND: u32 = 0x452294aa;
/// Querying this ID also returns the subobject at offset 0x10.
pub const IID_IGZ_UNKNOWN_UNDERGROUND: u32 = 0x0000_0001;

/// The ID requested from the occupant by `set_roads_translucent` and `do_occupant_inserted`. The network occupant's query returns its primary subobject, the network occupant interface.
pub const IID_NETWORK_OCCUPANT_A821EF94: u32 = 0xa821ef94;
/// Message posted by occupants that become translucent, from `set_roads_translucent` and `do_occupant_inserted`.
pub const MSG_OCCUPANT_TRANSLUCENCY: u32 = <msg::OccupantChanged as MessageId>::ID;
/// Flag de rede ligada/desligada (16384).
const NETWORK_FLAG_TRANSLUCENT: u32 = 0x4000;
/// Tipos de rede de superfície que ficam translúcidos (`(unsigned short)flags & 0x1f4f`).
const NETWORK_FLAGS_SURFACE: u32 = 0x1f4f;
/// Exclui da vista (`flags & 0x200000`).
const NETWORK_FLAG_EXCLUDED: u32 = 0x0020_0000;
/// In `ShutdownCustomView`, the choice between Set (when the flag is absent) and Clear (when it is
/// present) for the 0x4000 flag.
const NETWORK_FLAG_SHUTDOWN_CLEAR: u32 = 0x1000_0000;

pub struct UndergroundCustomView {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<UndergroundCustomView>,
    /// A list of the occupants left translucent, in insertion order (appending: the new node
    /// goes before the sentinel).
    list_20: RefCell<Vec<Rc<dyn NetworkOccupantInterface>>>,
    /// The IID of the network occupant of the view, written by the factories
    /// and read by no method of the class (0 in [`Self::new`]).
    pub network_gziid: Cell<u32>,
}

/// The pipe view has no behaviour of its own. Its destructor matches the base's: it restores the base vtable, clears the list, and runs the ref-count base's destructor. Same type as the base.
pub type PipeCustomView = UndergroundCustomView;
/// The subway view likewise has only its own destructor, identical to the base's. Same type as the base.
pub type SubwayCustomView = UndergroundCustomView;

/// `SL::spMS2` (kept as `dyn Any`): the framework's concrete service or a wrapped `Rc<dyn MessageServer2Interface>`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Shared condition for the translucency checks: the network is a surface network and is not excluded.
fn is_surface_network(flags: u32) -> bool {
    flags & NETWORK_FLAGS_SURFACE != 0 && flags & NETWORK_FLAG_EXCLUDED == 0
}

impl UndergroundCustomView {
    /// Constructor, inline in the pipe and subway factories. The reference count is zeroed;
    /// the list of translucent occupants starts empty.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| UndergroundCustomView {
            me: me.clone(),
            list_20: RefCell::new(Vec::new()),
            network_gziid: Cell::new(0),
        });
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn CustomView>));
        rc
    }

    /// Constructor: starts with an empty list and an initialised reference count, and stores the pipe occupant class ID 0x49c05b9f at offset 0x38. Returns the custom-view interface subobject at offset 0x10.
    pub fn new_pipe() -> Rc<Self> {
        let v = Self::new();
        v.network_gziid.set(0x49c0_5b9f);
        v
    }

    /// Built as [`Self::new_pipe`], but stores the subway occupant class ID 0xca16374f at offset 0x38.
    pub fn new_subway() -> Rc<Self> {
        let v = Self::new();
        v.network_gziid.set(0xca16_374f);
        v
    }

    /// Os ocupantes guardados em `list_20`, na ordem da lista.
    pub fn translucent_occupants(&self) -> Vec<Rc<dyn NetworkOccupantInterface>> {
        self.list_20.borrow().clone()
    }

    fn as_target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4UndergroundCustomView vivo") as TargetRef
    }

    /// Walks the occupants of the cell (x, z) through the occupant manager, and panics if there is no occupant manager. For each occupant that can be requested as a network occupant: if it is a surface network (`flags & 0x1f4f`, and without 0x200000), it sets flag 0x4000, calls SetTranslucency(true, 64), posts message 0x99ef1145, and appends it to the list, which keeps the reference. Otherwise it releases the occupant. The local `Vec` releases each occupant at the end of the pass. Returns nothing.
    pub fn set_roads_translucent(&self, x: i32, z: i32) {
        let om = ctx().occupant_manager();
        let cell = [x, z];
        let mut l104: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells_filter(&mut l104, Some(&cell), Some(&cell), None, 0xffff_ffff);
        for occ in &l104 {
            let Some(net) = occ.as_network_occupant() else {
                continue;
            };
            let flags = net.get_network_flag();
            if is_surface_network(flags) {
                net.set_network_flag(NETWORK_FLAG_TRANSLUCENT);
                net.set_translucency(true, 64);
                let o = net.as_occupant().expect("AsOccupant null");
                o.post_occupant_message(MSG_OCCUPANT_TRANSLUCENCY, 0);
                self.list_20.borrow_mut().push(net);
            }
        }
    }

    /// One pass of `set_roads_translucent`, without `SetTranslucency`. The occupant is requested as a network occupant. If it is a surface network, it sets flag 0x4000, posts message 0x99ef1145, and is appended to the list. Otherwise it is released. The received occupant is not released.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        let Some(net) = occ.as_network_occupant() else {
            return;
        };
        let flags = net.get_network_flag();
        if is_surface_network(flags) {
            net.set_network_flag(NETWORK_FLAG_TRANSLUCENT);
            let o = net.as_occupant().expect("AsOccupant null");
            o.post_occupant_message(MSG_OCCUPANT_TRANSLUCENCY, 0);
            self.list_20.borrow_mut().push(net);
        }
    }
}

/// Clears the list on drop, releasing any occupants still in it. Occupants left behind when the view is dropped without shutdown are therefore freed rather than leaked. This has no visible effect.
impl Drop for UndergroundCustomView {
    fn drop(&mut self) {
        self.list_20.get_mut().clear();
    }
}

impl Object for UndergroundCustomView {
    // Querying 0x8a175d6b or 1 returns the custom-view subobject at offset 0x10. Querying 0x452294aa returns the message-target subobject at offset 0x18. AddRef and Release use the default reference counting.
    framework::interfaces! { UndergroundCustomView {
        dyn CustomView,
        dyn MessageTarget2Interface,
        dyn Object,
    } }
}

impl CustomView for UndergroundCustomView {
    /// Reads the city's cell counts in X and Z, calls `set_roads_translucent` on every cell (X as the outer loop), and subscribes to the occupant-inserted message on the message service. There is no guard against repetition: an occupant spanning several cells is added to the list once per cell.
    fn init_custom_view(&self) -> bool {
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        for x in 0..cx {
            for z in 0..cz {
                self.set_roads_translucent(x, z);
            }
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null");
        ms2.subscribe::<msg::OccupantInserted>(&self.as_target());
        true
    }

    /// Unregisters the view's notification (id 0x99ef1142), then walks the occupant list from first to last. An occupant without network flag `0x1000_0000` gets flag 0x4000 set; one with it gets 0x4000 cleared. Each occupant is then released, and finally the list is cleared.
    fn shutdown_custom_view(&self) -> bool {
        let ms2 = sl_ms2().expect("SL::spMS2 null");
        ms2.unsubscribe::<msg::OccupantInserted>(&self.as_target());
        let list = std::mem::take(&mut *self.list_20.borrow_mut());
        for net in list {
            let flags = net.get_network_flag();
            if flags & NETWORK_FLAG_SHUTDOWN_CLEAR == 0 {
                net.set_network_flag(NETWORK_FLAG_TRANSLUCENT);
            } else {
                net.clear_network_flag(NETWORK_FLAG_TRANSLUCENT);
            }
            drop(net);
        }
        true
    }

    /// Does nothing.
    fn refresh_custom_view(&self) {}
}

impl MessageTarget2Interface for UndergroundCustomView {
    /// Handles the occupant-inserted message by calling `do_occupant_inserted` with the message's occupant, and always returns true. Panics if the message has no occupant.
    fn do_message(&self, msg: &MessageRef) -> bool {
        av_iface::msg::match_msg!(msg {
            av_iface::msg::OccupantInserted(m) => {
                let occ = m.occupant.expect("no occupant in 0x99ef1142: the original crashes");
                self.do_occupant_inserted(&occ);
            }
            _ => {}
        });
        true
    }
}

// The underground network tool (pipes and subway), built on the base network tool in network_tool.rs. Its two pure virtual methods (the network IID and the creation of underground occupants) are implemented by the subclass (pipe or subway tool), which is passed here as `this: &dyn UndergroundNetworkToolVirtuals`.

use crate::network_occupant::K_FLAG_FOR_NETWORK_TYPE;
use crate::network_tool::{CellInfoFields, ImmovablePortion, NetworkTool, NetworkToolHooks, SolvedCell};
use crate::network_world_cache::NetworkCellInfo as CacheCellInfo;
use crate::underground_connection_occupant::{
    UndergroundConnectionKind, UndergroundConnectionOccupant, UndergroundOccupantVirtuals,
};
use crate::vertex_ht_constraint_satisfier::VertexHtConstraintSatisfier;
use framework::libcxx::UnorderedSet;

/// The underground occupant's interface ID (1242607554), re-exported from the interface crate.
pub use av_iface::IID_UNDERGROUND_OCCUPANT;

/// What the interface lookup gives, seen as `UndergroundOccupant*`: the class IIDs
/// (0x49c05b9f pipe, 0xca16374f subway) answer `this`, the UndergroundOccupant, so the hit
/// is tested by the IID and the view is the occupant's UndergroundOccupant face (0x4a10afc2).
pub fn underground_view(obj: &Rc<dyn OccupantInterface>, iid: u32) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
    Rc::clone(obj).by_id(iid)?;
    obj.as_underground_occupant()
}
/// The three triangle flags that can be hidden by setting or clearing them as network flags.
pub const NETWORK_FLAGS_HIDDEN_TRIANGLES: [u32; 3] = [0x0100_0000, 0x0200_0000, 0x0400_0000];
/// Key for reloading network-specific info: this constant, 0x084344e0, and the network type.
pub const NETWORK_INFO_KEY_TYPE: u32 = 0x6534_284a;
pub const NETWORK_INFO_KEY_GROUP: u32 = 0x0843_44e0;
/// IID do exemplar pedido ao spRM (-1524539147).
pub const IID_ISC_RES_EXEMPLAR_A52160F5: u32 = 0xa521_60f5;
/// As propriedades lidas por `ReloadNetworkSpecificInfo`, na ordem.
pub const PROP_UNDERGROUND_DEPTH: u32 = 0xa96e_5641;
pub const PROP_UNDERGROUND_F640: u32 = 0x496e_564c;
pub const PROP_UNDERGROUND_F648: u32 = 0x096e_5653;
pub const PROP_UNDERGROUND_F644: u32 = 0x496e_5a36;
/// Edge combinations that make up a straight piece.
pub const STRAIGHT_EDGE_FLAGS: [u32; 6] =
    [0x0000_0301, 0x0002_0002, 0x0003_0100, 0x0100_0003, 0x0200_0200, 0x0301_0000];
/// `PropagateFromCell::kNextX` / kNextZ (lidos no oráculo: {-1, 0, 1, 0} e {0, -1, 0, 1}).
pub const K_NEXT_X: [i32; 4] = [-1, 0, 1, 0];
pub const K_NEXT_Z: [i32; 4] = [0, -1, 0, 1];
/// Preview flag (-2147483648): on when `building` is 0, off when constructed.
pub const NETWORK_FLAG_PREVIEW: u32 = 0x8000_0000;
/// Clears flag `16384` and sets flag `268435456`.
pub const NETWORK_FLAG_4000: u32 = 0x4000;
pub const NETWORK_FLAG_10000000: u32 = 0x1000_0000;
/// When placing starts, an occupant with flag 0x200000 set is left as it is.
pub const NETWORK_FLAG_200000: u32 = 0x0020_0000;
/// `StartPlacing`: the height difference that rebuilds the geometry (`0.001f`).
pub const VERTEX_HT_TOLERANCE: f32 = 0.001;
/// Vertex offset used when inserting network-specific constraints for a cell.
pub const UNDERGROUND_VERTEX_OFFSET: i32 = 100_000;
/// Lower bound of the underground terrain height range when updating occupant terrain heights.
pub const UNDERGROUND_RANGE_MIN: f32 = -500.0;

/// The slots of UndergroundOccupant (the concrete class, `underground_occupant.rs` and the pipe/subway subclasses) that
/// the tool calls besides NetworkOccupantInterface.
pub trait UndergroundToolOccupant: NetworkOccupantInterface {
    /// Sets the highlight on the underground occupant.
    fn set_highlight(&self, a: i32, b: bool);
    /// Sets the four vertex heights of the underground occupant.
    fn set_vertex_heights_103(&self, h: &[f32; 4]);
    /// Creates the geometry of the underground occupant.
    fn create_geometry(&self, b: bool);
    /// Creates the walls of the underground occupant.
    fn create_walls(&self, b: bool);
    /// Creates the floor of the underground occupant.
    fn create_floor(&self, b: bool);
    /// Creates the highlight of the underground occupant.
    fn create_highlight(&self, b: bool);
    /// Reads the four terrain heights of the underground occupant.
    fn get_terrain_heights(&self, h: &mut [f32; 4]);
    /// Sets the four terrain heights of the underground occupant.
    fn set_terrain_heights(&self, h: &[f32; 4]);
}

/// The pure NetworkTool slots here and implemented by the subclass (PipeTool, SubwayTool).
pub trait UndergroundNetworkToolVirtuals {
    /// Puro: devolve o IID do ocupante da rede.
    fn network_gziid(&self) -> u32;
    /// Puro: cria o ocupante da célula (`cell`, a saída do ocupante, a matriz de floats e o
    /// unsigned).
    fn create_underground_occupant(
        &self,
        cell: &mut CacheCellInfo,
        out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
        corners: &mut [[f32; 3]; 4],
        flags: u32,
    );
    /// The UndergroundOccupant* that `FindUndergroundOccupant` returns, seen with the tool's slots (in the original it is the
    /// same pointer; the port's QI gives `dyn UndergroundOccupantVirtuals`).
    fn tool_occupant_of(&self, occ: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundToolOccupant>>;
}

/// The methods of the vertex constraint satisfier that the bodies here call, in call order;
/// the real satisfier implements them, and the test puts a register in their place.
pub trait VertexConstraints {
    fn insert_fixed_vertex(&mut self, v: i32, h: f32);
    fn add_vertex_to_solve(&mut self, v: i32, h: f32);
    fn insert_range_constraint(&mut self, v: i32, lo: f32, hi: f32);
    fn insert_preferred_range_constraint(&mut self, v: i32, lo: f32, hi: f32);
    fn insert_preferred_value_constraint(&mut self, v: i32, h: f32);
    fn insert_equality_constraint(&mut self, a: i32, b: i32);
}

impl VertexConstraints for VertexHtConstraintSatisfier {
    fn insert_fixed_vertex(&mut self, v: i32, h: f32) {
        VertexHtConstraintSatisfier::insert_fixed_vertex(self, v, h);
    }
    fn add_vertex_to_solve(&mut self, v: i32, h: f32) {
        VertexHtConstraintSatisfier::add_vertex_to_solve(self, v, h);
    }
    fn insert_range_constraint(&mut self, v: i32, lo: f32, hi: f32) {
        VertexHtConstraintSatisfier::insert_range_constraint(self, v, lo, hi);
    }
    fn insert_preferred_range_constraint(&mut self, v: i32, lo: f32, hi: f32) {
        VertexHtConstraintSatisfier::insert_preferred_range_constraint(self, v, lo, hi);
    }
    fn insert_preferred_value_constraint(&mut self, v: i32, h: f32) {
        VertexHtConstraintSatisfier::insert_preferred_value_constraint(self, v, h);
    }
    fn insert_equality_constraint(&mut self, a: i32, b: i32) {
        VertexHtConstraintSatisfier::insert_equality_constraint(self, a, b);
    }
}

/// A base `NetworkTool` e os campos seguintes.
pub struct UndergroundNetworkTool {
    /// The network tool this tool builds on, `NetworkTool`.
    pub base: NetworkTool,
    /// Init feito.
    pub inited: Cell<u8>,
    /// A profundidade da rede (0xa96e5641).
    pub depth: Cell<f32>,
    /// (0x496e564c).
    pub clearance_640: Cell<f32>,
    /// (0x496e5a36).
    pub flag_644: Cell<bool>,
    /// (0x096e5653).
    pub clearance_648: Cell<f32>,
    /// The list of occupants that `AddCellPreview` created
    /// (added at the end; the list holds the reference).
    pub new_occupants: RefCell<Vec<Rc<dyn UndergroundToolOccupant>>>,
    /// A list of those that `AddCellPreview` found already in the cell.
    pub found_occupants: RefCell<Vec<Rc<dyn UndergroundToolOccupant>>>,
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_bool;
use framework::cast::*;

/// Reports whether the edges recorded for this network type form a straight line.
pub fn is_straight(edges_by_type: &[u32], network_type: usize) -> bool {
    STRAIGHT_EDGE_FLAGS.contains(&edges_by_type[network_type])
}

/// Straight-line check on a cached cell.
pub fn is_straight_cell(cell: &CacheCellInfo, network_type: usize) -> bool {
    STRAIGHT_EDGE_FLAGS.contains(&(cell.neighborhoods[network_type].0.cast_unsigned()))
}

/// Sets byte 0x18 of the cell, leaving the other three bytes of the `u32` unchanged.
fn set_byte18(cell: &mut CacheCellInfo, v: u8) {
    cell.words_18[0] = (cell.words_18[0] & !0xff) | u32::from(v);
}

/// A faixa (min, max) do vértice `k` (0x70 + 8k) ou a preferida (0x90 + 8k).
fn range_at(cell: &CacheCellInfo, base: usize, k: usize) -> (f32, f32) {
    (f32::from_bits(cell.word_at(base + 8 * k)), f32::from_bits(cell.word_at(base + 8 * k + 4)))
}

fn set_range_at(cell: &mut CacheCellInfo, base: usize, k: usize, lo: f32, hi: f32) {
    cell.set_word_at(base + 8 * k, lo.to_bits());
    cell.set_word_at(base + 8 * k + 4, hi.to_bits());
}

/// Recomputes the cell's edge field as the OR of the 13 neighborhoods, by type.
fn recompute_edges_from_all_types(cell: &mut CacheCellInfo) {
    let mut r = 0u32;
    for n in &cell.neighborhoods {
        r |= n.0.cast_unsigned();
    }
    cell.neighborhood_54 = TileNeighborhoodCompact(r.cast_signed());
}

/// `minss`: `a < b ? a : b` (o segundo operando com NaN).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

impl UndergroundNetworkTool {
    /// Builds the tool for the given network type, with the once-init flag cleared and both occupant lists empty.
    pub fn new(network_type: u32) -> Self {
        let base = NetworkTool::new(network_type);
        Self {
            base,
            inited: Cell::new(0),
            depth: Cell::new(0.0),
            clearance_640: Cell::new(0.0),
            flag_644: Cell::new(false),
            clearance_648: Cell::new(0.0),
            new_occupants: RefCell::new(Vec::new()),
            found_occupants: RefCell::new(Vec::new()),
        }
    }

    /// A set of unsigned integers, the cells of `UpdateUndergroundOccupantTerrainHeights`,
    /// read by `StartPlacing`: the base's field, `NetworkTool::smoothing_cells` (the provisional
    /// copies are gone; a single memory cell, as in the original).
    pub fn set_128(&self) -> &RefCell<UnorderedSet<u32>> {
        &self.base.smoothing_cells
    }

    /// An unsigned integer set (the fixed vertices read by InsertRangeConstraintsForCell):
    /// `NetworkTool::smoothing_verts` of the base.
    pub fn set_150(&self) -> &RefCell<UnorderedSet<u32>> {
        &self.base.smoothing_verts
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.base.terrain.borrow().clone().expect("cSC4NetworkTool+0x80 (terreno)")
    }

    /// A float of `placement_params` picked by absolute offset: the head value or the later value.
    fn placement_f32(&self, abs: usize) -> f32 {
        let p = self.base.placement_params.borrow();
        let b: [u8; 4] = if abs >= 0x540 {
            let i = abs - 0x540;
            [p.mid40[i], p.mid40[i + 1], p.mid40[i + 2], p.mid40[i + 3]]
        } else {
            let i = abs - 0x500;
            [p.head[i], p.head[i + 1], p.head[i + 2], p.head[i + 3]]
        };
        f32::from_le_bytes(b)
    }

    /// Liga (`building` = 0, prévia) ou desliga (construindo) a flag 0x80000000.
    fn mark_preview(&self, occ: &dyn UndergroundToolOccupant) {
        if self.base.building() == 0 {
            occ.set_network_flag(NETWORK_FLAG_PREVIEW);
        } else {
            occ.clear_network_flag(NETWORK_FLAG_PREVIEW);
        }
    }

    /// Nothing beyond the base destructor; in this port, dropping the fields is the cleanup.
    pub fn drop_d2(&mut self) {}

    /// Does nothing.
    pub fn clear_occupant_highlights(&self) {}
    pub fn stop_pick_at_water(&self) -> bool {
        false
    }
    pub fn allow_bridges(&self) -> bool {
        false
    }
    pub fn allow_tunnels(&self) -> bool {
        false
    }
    pub fn is_stopped_by_water(&self) -> bool {
        false
    }
    pub fn should_auto_connect(&self) -> bool {
        true
    }
    pub fn check_for_good_terrain(&self, _err: &mut i32) -> bool {
        true
    }
    pub fn can_tiles_be_supported_on_terrain(&self, _network_type: u32) -> bool {
        true
    }
    /// Does nothing.
    pub fn update_terrain_heights(&self, _cells: &mut Vec<u32>) {}
    /// Does nothing.
    pub fn check_for_reserved_tiles(&self, _err: &mut i32, _network_type: u32, _b: bool) {}
    /// Does nothing.
    pub fn apply_plane_constraint_to_regular_cells(&self, _portions: &mut Vec<ImmovablePortion>) {}
    /// Does nothing.
    pub fn destroy_hilighted_occupants(&self) {}
    /// Returns the argument unchanged.
    pub fn update_occupant_highlights(&self, a: i32) -> i32 {
        a
    }

    /// Returns the network height: the terrain height `h` minus the tunnel depth.
    pub fn get_network_height_for_terrain_height(&self, h: f32) -> f32 {
        h - self.depth.get()
    }

    /// Returns the resolved height for the vertex or, if none is set, the terrain altitude at that vertex minus the depth.
    pub fn get_network_vertex_ht(&self, vert: i32) -> f32 {
        if let Some(h) = self.base.satisfier_228.borrow().height(vert) {
            return h;
        }
        self.terrain().get_altitude_by_index(vert) - self.depth.get()
    }

    /// Produces no output and does nothing itself; the subclass's occupant-creation hook creates the occupant with the same arguments.
    pub fn create_network_occupant(
        &self,
        this: &dyn UndergroundNetworkToolVirtuals,
        cell: &mut CacheCellInfo,
        out: Option<&mut Option<Rc<dyn NetworkOccupantInterface>>>,
        corners: &mut [[f32; 3]; 4],
        flags: u32,
    ) {
        let Some(out) = out else { return };
        let mut occ = None;
        this.create_underground_occupant(cell, &mut occ, corners, flags);
        *out = occ.map(|o| o as Rc<dyn NetworkOccupantInterface>);
    }

    /// Reloads the network's properties from the property manager, keyed by the network type: the depth, plus a float and a bool field, each only if that property exists.
    pub fn reload_network_specific_info(&self, network_type: u32) {
        let key = PersistResourceKey {
            type_id: NETWORK_INFO_KEY_TYPE,
            group_id: NETWORK_INFO_KEY_GROUP,
            instance_id: network_type,
        };
        // Looks up the resource `key` with type 0xa52160f5 through the resource manager;
        // the original does not test the resource manager for null.
        let Some(ex) = av_iface::sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &key) else { return };
        // The property holder of the exemplar (no null check in the original).
        let h = ex.as_isc_property_holder().expect("cISCResExemplar sem property holder");
        let h: &dyn PropertyHolderInterface = &*h;
        let mut v = self.depth.get();
        prop_f32(h, PROP_UNDERGROUND_DEPTH, &mut v);
        self.depth.set(v);
        let mut v = self.clearance_640.get();
        prop_f32(h, PROP_UNDERGROUND_F640, &mut v);
        self.clearance_640.set(v);
        let mut v = self.clearance_648.get();
        prop_f32(h, PROP_UNDERGROUND_F648, &mut v);
        self.clearance_648.set(v);
        let mut b = self.flag_644.get();
        prop_bool(h, PROP_UNDERGROUND_F644, &mut b);
        self.flag_644.set(b);
        // Release do exemplar: o drop do Rc.
    }

    /// Returns the last occupant in the cell that responds to the interface `iid`.
    pub fn find_underground_occupant(x: i32, z: i32, iid: u32) -> Option<Rc<dyn UndergroundOccupantVirtuals>> {
        let mut list = Vec::new();
        let cell = [x, z];
        let mgr = ctx().occupant_manager();
        mgr.get_occupants_by_standard_city_cells_filter(&mut list, Some(&cell), Some(&cell), None, 0xffff_ffff);
        list.iter().rev().find_map(|occ| underground_view(occ, iid))
    }

    /// Same lookup as the underground occupant search, reached through the tool's own methods.
    fn find_tool_occupant(
        this: &dyn UndergroundNetworkToolVirtuals,
        x: i32,
        z: i32,
        out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
        iid: u32,
    ) -> bool {
        let found = Self::find_underground_occupant(x, z, iid);
        let r = found.is_some();
        *out = found.and_then(|f| this.tool_occupant_of(&f));
        r
    }

    /// Returns the last underground connection occupant in the cell (matched by interface id) whose `kind` equals the given kind.
    pub fn find_underground_connection_occupant(
        x: i32,
        z: i32,
        kind: u32,
    ) -> Option<Rc<dyn UndergroundConnectionKind>> {
        let mut list = Vec::new();
        let cell = [x, z];
        let mgr = ctx().occupant_manager();
        mgr.get_occupants_by_standard_city_cells_filter(&mut list, Some(&cell), Some(&cell), None, 0xffff_ffff);
        list.iter().rev().find_map(|occ| {
            framework::concrete_slot::role_of::<dyn UndergroundConnectionKind, _>(occ)
                .filter(|c| c.connection_kind() == kind)
        })
    }

    /// Clears the three triangle flags, then sets the ones the occupant's hidden-triangle query asks for: the first if hidden, the other two if not.
    pub fn set_quad_triangles_to_draw(
        &self,
        occ: &dyn NetworkOccupantInterface,
        _neighborhood: &TileNeighborhoodCompact,
    ) {
        let Some(u) = occ.as_underground_occupant() else { return };
        for f in NETWORK_FLAGS_HIDDEN_TRIANGLES {
            occ.clear_network_flag(f);
        }
        let (mut a, mut b, mut c) = (false, false, false);
        u.get_hidden_triangles(&mut a, &mut b, &mut c);
        if a {
            occ.set_network_flag(NETWORK_FLAGS_HIDDEN_TRIANGLES[0]);
        }
        if !b {
            occ.set_network_flag(NETWORK_FLAGS_HIDDEN_TRIANGLES[1]);
        }
        if !c {
            occ.set_network_flag(NETWORK_FLAGS_HIDDEN_TRIANGLES[2]);
        }
    }

    // ---- R-O1-01 ----

    /// `existed` starts as true. If the cell already holds an occupant for this network (looked up by its network interface id), only the preview flag is set (0x80000000, when the tool's preview flag is 0) and the function returns true.
    /// Otherwise a new occupant is created (returning false if none is made), given the preview flag, its quad draw set from the id and rotation, and its terrain heights set at the four vertices from the terrain altitudes. Its walls and floor are created without the extra option, `existed` is set to false, and the function returns true.
    pub fn create_new_underground_occupant(
        &self,
        this: &dyn UndergroundNetworkToolVirtuals,
        cell: &mut CacheCellInfo,
        solved: &SolvedCell,
        out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
        existed: &mut bool,
    ) -> bool {
        *existed = true;
        let (x, z) = (cell.x().cast_signed(), cell.z().cast_signed());
        let iid = this.network_gziid();
        if Self::find_tool_occupant(this, x, z, out, iid) {
            let occ = out.clone().expect("cSC4UndergroundOccupant achado");
            self.mark_preview(&*occ);
            return true;
        }
        let mut corners = [[0f32; 3]; 4];
        this.create_underground_occupant(cell, out, &mut corners, 0);
        let Some(occ) = out.clone() else { return false };
        self.mark_preview(&*occ);
        occ.set_quad_draw(solved.id, solved.rotation);
        let terrain = self.terrain();
        let mut h = [0f32; 4];
        for (k, v) in h.iter_mut().enumerate() {
            *v = terrain.get_altitude_by_index(cell.vertex(k));
        }
        occ.set_terrain_heights(&h);
        occ.create_walls(false);
        occ.create_floor(false);
        *existed = false;
        true
    }

    /// Calls the base class's insert-occupants routine directly. The base returns no value and no caller reads this result, so this always returns false.
    fn base_insert_occupants_for_solved_cells(
        &self,
        cells: &mut [SolvedCell],
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        b: bool,
    ) -> bool {
        self.base.insert_occupants_for_solved_cells(cells, list, b);
        false
    }

    /// Inserts occupants for solved cells. The base class's insertion runs first. In preview mode without `b`, its bool is returned as is. Otherwise, for each solved cell in order: fetch the cell info and create a new underground occupant. If one results, set its vertex heights, create its geometry (passing whether it already existed), set the edge-types flag from the type and the type's edges, clear network flag 0x4000 and set `0x1000_0000`. A new occupant is also inserted into the cell's occupant slot when the tool's insertion state allows it. Each occupant is then released. Returns the last bool, which is the base's result when the vector is empty.
    pub fn insert_occupants_for_solved_cells(
        &self,
        this: &dyn UndergroundNetworkToolVirtuals,
        cells: &mut [SolvedCell],
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        b: bool,
    ) -> bool {
        let mut r = self.base_insert_occupants_for_solved_cells(cells, list, b);
        if self.base.building() == 0 && !b {
            return r;
        }
        let t = self.base.network_type() as usize;
        for s in cells.iter().copied() {
            // GetCellInfo returns the cache pointer (null: the original falls over).
            let mut cell = self.base.copy_cell_info(s.cell).expect("GetCellInfo null: the original falls over");
            let mut occ = None;
            let mut existed = false;
            r = self.create_new_underground_occupant(this, &mut cell, &s, &mut occ, &mut existed);
            if r {
                let o = occ.expect("ocupante");
                let mut h = [0f32; 4];
                for (k, v) in h.iter_mut().enumerate() {
                    *v = cell.height(k);
                }
                o.set_vertex_heights_103(&h);
                o.create_geometry(existed);
                o.set_edge_types_flag(
                    NetworkManager_eNetworkType(t.trunc::<u32>()),
                    cell.neighborhoods[t].0.cast_unsigned(),
                );
                o.clear_network_flag(NETWORK_FLAG_4000);
                o.set_network_flag(NETWORK_FLAG_10000000);
                if !existed && let Some(om) = self.base.occupant_manager.borrow().clone() {
                    let a = o.as_occupant();
                    let ok = om.insert_occupant(a.as_ref(), self.base.insert_occupant_arg());
                    cell.set_byte_at(0x5c, u8::from(ok));
                }
                drop(o);
            }
            self.base.store_cell_info(s.cell, cell);
        }
        r
    }

    /// Initializes only once: the base's init runs on the first call; always returns true.
    pub fn init(&self) -> bool {
        if self.inited.get() != 0 {
            return true;
        }
        self.inited.set(1);
        self.base_init();
        true
    }

    /// The base's init, which dispatches to this class's override of the reload-network-specific-info hook through the vtable.
    fn base_init(&self) -> bool {
        self.base.init_by(&|id| self.reload_network_specific_info(id))
    }

    /// Returns true if init never ran. Otherwise clears the init flag, releases every occupant in both preview lists (first to last), clears the lists, and runs the base shutdown.
    pub fn shutdown(&self) -> bool {
        if self.inited.get() == 0 {
            return true;
        }
        self.inited.set(0);
        let l = std::mem::take(&mut *self.new_occupants.borrow_mut());
        for o in l {
            drop(o);
        }
        let l = std::mem::take(&mut *self.found_occupants.borrow_mut());
        for o in l {
            drop(o);
        }
        self.base.shutdown()
    }

    /// Does nothing without a cell. If the cell's flag is set, defers to the base's constraint insertion. Otherwise inserts the range constraints of the four vertices against the tool's constraint satisfier ([`Self::range_constraints_with`]).
    pub fn insert_range_constraints_for_cell(&self, id: u32) {
        let Some(cell) = self.base.copy_cell_info(id) else { return };
        if cell.byte_at(0x5e) != 0 {
            self.base_insert_range_constraints_for_cell(id);
            return;
        }
        let terrain = self.terrain();
        let mut sat = self.base.satisfier_228.borrow_mut();
        self.range_constraints_with(&cell, &mut *sat, &|v| terrain.get_altitude_by_index(v));
    }

    /// Base version of this insertion; the base type's signature is not yet defined, and its hook is still `todo!`.
    fn base_insert_range_constraints_for_cell(&self, id: u32) {
        self.base.insert_range_constraints_for_cell(id);
    }

    /// Body of the range-constraint insertion after the flag check. If the first flag is set, inserts a
    /// fixed vertex at each of the four vertices with the given height.
    /// Otherwise, for each vertex: add it to the solve; if it is in the fixed set, insert it as fixed.
    /// Otherwise, with `h` = terrain altitude minus depth, insert a range constraint from min(h, range
    /// min) to min(h, range max), insert a preferred range constraint with the preferred range, and,
    /// if the second flag is set, a preferred value constraint at the height.
    /// The terrain altitude is read from the terrain source.
    pub fn range_constraints_with(
        &self,
        cell: &CacheCellInfo,
        sat: &mut dyn VertexConstraints,
        alt: &dyn Fn(i32) -> f32,
    ) {
        if cell.byte_at(0x5b) != 0 {
            for k in 0..4 {
                sat.insert_fixed_vertex(cell.vertex(k), cell.height(k));
            }
            return;
        }
        for k in 0..4 {
            let v = cell.vertex(k);
            sat.add_vertex_to_solve(v, cell.height(k));
            if self.set_150().borrow().contains(&(v.cast_unsigned())) {
                sat.insert_fixed_vertex(v, cell.height(k));
            } else {
                let h = alt(v) - self.depth.get();
                let (r0, r1) = range_at(cell, 0x70, k);
                sat.insert_range_constraint(v, minss(h, r0), minss(h, r1));
                let (p0, p1) = range_at(cell, 0x90, k);
                sat.insert_preferred_range_constraint(v, minss(h, p0), minss(h, p1));
                if cell.byte_at(0x59) != 0 {
                    sat.insert_preferred_value_constraint(v, cell.height(k));
                }
            }
        }
    }

    /// Delegates to [`Self::network_specific_constraints_into`].
    pub fn insert_network_specific_constraints_for_cell(&self, id: u32) {
        let Some(cell) = self.base.copy_cell_info(id) else { return };
        let mut sat = self.base.satisfier_228.borrow_mut();
        self.network_specific_constraints_into(&cell, &mut *sat);
    }

    /// Body of the network-specific constraint insertion for the cell: if the first flag is set,
    /// nothing is done. The piece comes from the occupant's piece id or, if the fourth flag is set,
    /// from the resolved cell's piece field; the occupied-cell query is not used.
    /// Pieces 0, 768, 2048, 2560, 5120, 19200 and 85504 have no constraint. For the others, the
    /// neighboring vertex heights are tied equal, plus an extra constraint of 100000 when the third
    /// flag is set, when they differ and both are non-negative.
    pub fn network_specific_constraints_into(&self, cell: &CacheCellInfo, sat: &mut dyn VertexConstraints) {
        if cell.byte_at(0x5b) != 0 {
            return;
        }
        // A cell with no resolved piece yet (a negative index) is read from its occupant.
        let piece: i32 = if cell.byte_at(0x5f) == 0 || cell.solved_cell_id < 0 {
            let Some(occ) = cell.occupant.clone() else { return };
            let p = occ.piece_id();
            let (mut x, mut z) = (0u32, 0u32);
            occ.get_occupied_cell(&mut x, &mut z);
            p
        } else {
            self.base.solved_cells.borrow()[cell.solved_cell_id.wrap::<usize>()].id.cast_signed()
        };
        if piece > 2559 {
            if piece <= 19199 {
                if piece == 2560 {
                    return;
                }
            } else if piece == 19200 {
                return;
            }
            if piece == 85504 || piece == 5120 {
                return;
            }
        }
        if !(piece <= 767 || (piece != 768 && piece != 2048)) {
            return;
        }
        if piece == 0 {
            return;
        }
        let off = if cell.byte_at(0x5e) == 0 { 0 } else { UNDERGROUND_VERTEX_OFFSET };
        for k in 0..3 {
            let a = cell.vertex(k);
            let b = cell.vertex(k + 1);
            let va = a.wrapping_add(off);
            let vb = b.wrapping_add(off);
            if a != b && (vb | va) >= 0 {
                sat.insert_equality_constraint(va, vb);
            }
        }
    }

    /// Builds cell info for the current placement tiles; the network-type argument is not read. For each valid step and each cell in its range from first to last:
    /// If no cell exists in the cache, creates one at x, z with the type's flag, the step fields, the step-is-not-regular flag when the step type is nonzero, a flag when the type is 3, and the four vertices (z*W+x, +W, +W+1, +1, where W is the grid width). For each vertex, with h = terrain minus depth: height h, range (h minus a range offset, h), preferred (h, h).
    /// If a cell exists: adds the type's flag, sets the step, sets the not-regular flag if the step is not regular, and per vertex sets range (h minus a second range offset, h) and preferred min(h, height) at both ends.
    pub fn create_cell_infos_for_current_placement_tiles(&self, _network_type: u32) {
        let t = self.base.network_type() as usize;
        let flag = K_FLAG_FOR_NETWORK_TYPE[t];
        let depth = self.depth.get();
        let terrain = self.terrain();
        for step in 0..self.base.valid_step_count() {
            let st = self.base.dragged_steps.borrow()[step.wrap::<usize>()];
            // The comparison `(int)first <= last` is unsigned.
            if st.first > st.last {
                continue;
            }
            let mut i = st.first;
            loop {
                let p = self.base.dragged_cells.borrow()[i as usize];
                let (x, z) = (p.x, p.y);
                let id = (z << 16).wrapping_add(x);
                let hit = self.base.get_cell_info(id, |c| {
                    c.words_00[2] |= flag;
                    set_byte18(c, 1);
                    c.words_18[1] = step.cast_unsigned();
                    if st.kind != 0 {
                        c.set_byte_at(0x5b, 1);
                    }
                    let f514 = self.placement_f32(0x514);
                    for k in 0..4 {
                        let h = terrain.get_altitude_by_index(c.vertex(k)) - depth;
                        let lo = h - f514;
                        set_range_at(c, 0x70, k, lo, h);
                        let p = minss(h, c.height(k));
                        set_range_at(c, 0x90, k, p, p);
                    }
                });
                if hit.is_none() {
                    let mut c = CacheCellInfo { words_00: [x, z, flag], ..CacheCellInfo::default() };
                    set_byte18(&mut c, 1);
                    c.words_18[1] = step.cast_unsigned();
                    c.set_byte_at(0x59, 0);
                    c.set_byte_at(0x5b, u8::from(st.kind != 0));
                    c.set_byte_at(0x5c, 0);
                    c.set_byte_at(0x5d, u8::from(st.kind == 3));
                    c.set_byte_at(0x5e, 0);
                    c.set_byte_at(0x5a, 0);
                    let w = self.base.vert_count_x();
                    let row = (z.cast_signed()).wrapping_mul(w);
                    let base_vert = row.wrapping_add(x.cast_signed());
                    let verts = [
                        base_vert,
                        base_vert.wrapping_add(w),
                        w.wrapping_add(base_vert).wrapping_add(1),
                        row.wrapping_add(x.cast_signed()).wrapping_add(1),
                    ];
                    for (k, v) in verts.iter().enumerate() {
                        c.set_word_at(0xb0 + 4 * k, (*v).cast_unsigned());
                    }
                    let f540 = self.placement_f32(0x540);
                    for (k, &vert) in verts.iter().enumerate() {
                        let h = terrain.get_altitude_by_index(vert) - depth;
                        c.set_height(k, h);
                        set_range_at(&mut c, 0x70, k, h - f540, h);
                        set_range_at(&mut c, 0x90, k, h, h);
                    }
                    // Creating the cell and copying it: the copied pointer is null, so no reference
                    // count is changed.
                    self.base.store_cell_info(id, c);
                }
                i = i.wrapping_add(1);
                if i > st.last {
                    break;
                }
            }
        }
    }

    /// Adds a preview for a cell. If the cell's flag is clear, does nothing. Otherwise builds a copy of the cell with heights terrain minus depth at the four vertices.
    /// If the cell already holds an occupant for this network (found by its network interface), the copy goes to the second preview list. Otherwise a new underground occupant is created from the copy: when created, its flag 1 is cleared, its highlight is created, and if the insert flag is set it is inserted into the original cell's occupant list (not the copy's). It goes to the first preview list.
    /// Any existing occupant gets its highlight turned on without animation. The copy releases its occupant reference.
    pub fn add_cell_preview(
        &self,
        this: &dyn UndergroundNetworkToolVirtuals,
        cell: &mut CacheCellInfo,
        solved: &SolvedCell,
    ) {
        if cell.byte18() == 0 {
            return;
        }
        let mut copy = cell.clone();
        let terrain = self.terrain();
        let depth = self.depth.get();
        for k in 0..4 {
            let h = terrain.get_altitude_by_index(cell.vertex(k)) - depth;
            copy.set_height(k, h);
        }
        let (x, z) = (cell.x().cast_signed(), cell.z().cast_signed());
        let iid = this.network_gziid();
        let mut occ: Option<Rc<dyn UndergroundToolOccupant>> = None;
        if Self::find_tool_occupant(this, x, z, &mut occ, iid) {
            let o = occ.clone().expect("ocupante achado");
            self.found_occupants.borrow_mut().push(o);
        } else {
            let mut existed = false;
            if self.create_new_underground_occupant(this, &mut copy, solved, &mut occ, &mut existed) {
                let o = occ.clone().expect("ocupante criado");
                let a = o.as_occupant().expect("AsOccupant null");
                a.clear_flag(1);
                o.create_highlight(true);
                if !existed && let Some(om) = self.base.occupant_manager.borrow().clone() {
                    let ok = om.insert_occupant(Some(&a), self.base.insert_occupant_arg());
                    cell.set_byte_at(0x5c, u8::from(ok));
                }
                self.new_occupants.borrow_mut().push(o);
            }
        }
        if let Some(o) = occ {
            o.set_highlight(1, false);
        }
        drop(copy);
    }

    /// Clears the cell previews. For each occupant in the first preview list, in order: turns off its highlight; if the insert flag is set and its flags have bit 1 set, removes it from the cell's occupant list without notifying; then shuts it down and releases it.
    /// For the second list: turns off its highlight and releases it. Then empties both lists and runs the base's clear.
    pub fn clear_cell_previews(&self) {
        let l = std::mem::take(&mut *self.new_occupants.borrow_mut());
        for o in l {
            o.set_highlight(0, false);
            if let Some(om) = self.base.occupant_manager.borrow().clone() {
                let a = o.as_occupant().expect("AsOccupant null");
                if a.get_flags() & 1 != 0 {
                    om.remove_occupant(Some(&a), false, self.base.insert_occupant_arg());
                }
            }
            o.shutdown();
            drop(o);
        }
        let l = std::mem::take(&mut *self.found_occupants.borrow_mut());
        for o in l {
            o.set_highlight(0, false);
            drop(o);
        }
        self.base.clear_cell_previews();
    }

    /// Starts placing: for each cache cell in order, if its flag is clear or its placement flag is set, and its id is in the tool's set, the cell's underground occupant (if any, and without flag 0x200000) compares its vertex heights with the network vertex heights of the four vertices.
    /// Any difference above 0.001 sets the new heights and recreates the geometry. The occupant is then released.
    pub fn start_placing(&self, this: &dyn UndergroundNetworkToolVirtuals) {
        let mut cells = Vec::new();
        self.base.world_cache.borrow().get_all_cells(&mut cells);
        for c in &cells {
            if !(c.byte_at(0x5c) == 0 || c.byte18() != 0) {
                continue;
            }
            let id = c.x().wrapping_add(c.z() << 16);
            if !self.set_128().borrow().contains(&id) {
                continue;
            }
            let mut occ = None;
            Self::find_tool_occupant(this, c.x().cast_signed(), c.z().cast_signed(), &mut occ, this.network_gziid());
            let Some(o) = occ else { continue };
            if !o.has_network_flag(NETWORK_FLAG_200000) {
                let mut cur = [0f32; 4];
                o.get_vertex_heights(&mut cur);
                let mut new = [0f32; 4];
                let mut changed = false;
                for k in 0..4 {
                    // Slot 75 of this: this class's own (the subclasses do not swap it).
                    let h = self.get_network_vertex_ht(c.vertex(k));
                    new[k] = h;
                    if (h - cur[k]).abs() > VERTEX_HT_TOLERANCE {
                        changed = true;
                    }
                }
                if changed {
                    o.set_vertex_heights_103(&new);
                    o.create_geometry(true);
                }
            }
            drop(o);
        }
    }

    /// Calls the base's smoothing routine directly; the hooks it invokes dispatch to this class's overrides.
    fn base_smoothen_network(&self, a: i32) -> bool {
        self.base.smoothen_network(a)
    }

    /// The incoming vector is not used. Clears the cache and both cell lists.
    /// Each occupant whose terrain heights differ from the cell's corner altitudes becomes a new cell in the cache. The cell takes the occupant's heights, the edge types of the network type, height ranges from -500 up to the height minus the depth, and a preferred height per corner. Its vertex index records the resolved corner. The cell is added to both lists, and its piece id, rotation and id are recorded.
    /// Then steps 2, 1 and 2 run, followed by a smoothing pass with a value of 2.
    /// Failed cells: each resolved cell with an underground occupant whose heights, plus the two depth offsets, are all below the terrain gets its terrain heights set and joins the local list. The received occupant is left alone and not released. Other occupants are destroyed through the network manager, and their list is released through the occupant manager.
    /// Succeeded cells: each solved cell id with an occupant gets the resolved heights, vertex heights and terrain heights set (terrain at the vertices), and joins the local list. The received occupant is released.
    /// Finally, each occupant in the local list has its geometry created, is made unusable, has its path info released, is made usable again, and is released. Occupants left in the received list are released, which empties it. Both lists end empty.
    pub fn update_underground_occupant_terrain_heights(
        &self,
        this: &dyn UndergroundNetworkToolVirtuals,
        _cells: Vec<GridPoint<u32>>,
        occupants: &mut Vec<Rc<dyn UndergroundToolOccupant>>,
        network_type: u32,
    ) {
        let mut done: Vec<Rc<dyn UndergroundToolOccupant>> = Vec::new();
        self.base.world_cache.borrow_mut().clear();
        self.set_128().borrow_mut().clear();
        self.base.solved_cells.borrow_mut().clear();
        let sp_terrain = ctx().terrain();
        let depth = self.depth.get();
        for occ in occupants.iter() {
            let mut th = [0f32; 4];
            occ.get_terrain_heights(&mut th);
            let (mut x, mut z) = (0u32, 0u32);
            occ.get_occupied_cell(&mut x, &mut z);
            let mut corners = [0f32; 4];
            sp_terrain.get_cell_corner_altitudes(x, z, &mut corners);
            if (0..4).all(|k| th[k] == corners[k]) {
                continue;
            }
            let mut c = CacheCellInfo::default();
            let mut vh = [0f32; 4];
            occ.get_vertex_heights(&mut vh);
            c.words_00 = [x, z, K_FLAG_FOR_NETWORK_TYPE[network_type as usize]];
            set_byte18(&mut c, 0);
            c.words_18[1] = 0xffff_ffff;
            // The second flag (u32) = 0x01000000: the byte right after it = 1; the u16 after that =
            // 0; the fourth flag = 1.
            c.set_word_at(0x59, 0x0100_0000);
            c.set_byte_at(0x5d, 0);
            c.set_byte_at(0x5e, 0);
            c.set_byte_at(0x5f, 1);
            let t = self.base.network_type() as usize;
            c.neighborhoods[t] =
                TileNeighborhoodCompact(occ.get_edge_types_flag(NetworkManager_eNetworkType(network_type)));
            recompute_edges_from_all_types(&mut c);
            for (k, v) in vh.iter().enumerate() {
                c.set_height(k, *v);
            }
            for (k, corner) in corners.iter().enumerate() {
                let h = *corner - depth;
                set_range_at(&mut c, 0x70, k, UNDERGROUND_RANGE_MIN, h);
                set_range_at(&mut c, 0x90, k, h, h);
            }
            let w = self.base.vert_count_x().cast_unsigned();
            let row = w.wrapping_mul(z);
            let base_vert = row.wrapping_add(x);
            let verts = [
                base_vert,
                base_vert.wrapping_add(w),
                w.wrapping_add(base_vert).wrapping_add(1),
                row.wrapping_add(x).wrapping_add(1),
            ];
            for (k, v) in verts.iter().enumerate() {
                c.set_word_at(0xb0 + 4 * k, *v);
            }
            c.solved_cell_id = self.base.solved_cells.borrow().len().trunc::<i32>();
            let id = (z << 16).wrapping_add(x);
            self.base.store_cell_info(id, c);
            let solved = SolvedCell {
                id: occ.piece_id().cast_unsigned(),
                rotation: occ.get_rotation_and_flip().trunc::<u8>(),
                cell: id,
            };
            self.set_128().borrow_mut().insert(id);
            self.base.solved_cells.borrow_mut().push(solved);
        }
        self.base.store_total_step_count(2);
        self.base.store_straight_step_count(1);
        self.base.store_valid_step_count(2);
        if self.base_smoothen_network(2) {
            let ids: Vec<u32> = self.set_128().borrow().iter().copied().collect();
            for id in ids {
                let (cx, cz, verts) = {
                    let mut wc = self.base.world_cache.borrow_mut();
                    let c = wc.create_cell(id);
                    (c.x(), c.z(), [c.vertex(0), c.vertex(1), c.vertex(2), c.vertex(3)])
                };
                let mut found = None;
                if !Self::find_tool_occupant(this, cx.cast_signed(), cz.cast_signed(), &mut found, this.network_gziid())
                {
                    continue;
                }
                let u = found.expect("ocupante achado");
                let terrain = self.terrain();
                let mut th = [0f32; 4];
                let mut heights = [0f32; 4];
                {
                    let mut wc = self.base.world_cache.borrow_mut();
                    let c = wc.create_cell(id);
                    for k in 0..4 {
                        th[k] = terrain.get_altitude_by_index(verts[k]);
                        let h = self.base.satisfier_228.borrow().height(verts[k]).unwrap_or_else(|| c.height(k));
                        c.set_height(k, h);
                        heights[k] = h;
                    }
                }
                u.set_vertex_heights_103(&heights);
                u.set_terrain_heights(&th);
                if let Some(i) = occupants.iter().position(|o| Rc::ptr_eq(o, &u)) {
                    // Release do nó e erase.
                    drop(occupants.remove(i));
                }
                done.push(u);
            }
        } else {
            let clearance = self.clearance_648.get() + self.clearance_640.get();
            let mut to_destroy: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            let solved = self.base.solved_cells.borrow().clone();
            for s in &solved {
                let cell = self.base.world_cache.borrow_mut().create_cell(s.cell).clone();
                let mut found = None;
                if !Self::find_tool_occupant(
                    this,
                    cell.x().cast_signed(),
                    cell.z().cast_signed(),
                    &mut found,
                    this.network_gziid(),
                ) {
                    continue;
                }
                let u = found.expect("ocupante achado");
                let mut vh = [0f32; 4];
                u.get_vertex_heights(&mut vh);
                let terrain = self.terrain();
                let mut th = [0f32; 4];
                let mut ok = true;
                for k in 0..4 {
                    th[k] = terrain.get_altitude_by_index(cell.vertex(k));
                    if vh[k] + clearance > th[k] {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    u.set_terrain_heights(&th);
                    if let Some(i) = occupants.iter().position(|o| Rc::ptr_eq(o, &u)) {
                        // erase without Release (the reference passes to the local list).
                        std::mem::forget(occupants.remove(i));
                    }
                    done.push(u);
                } else {
                    // AsOccupant (slot 48) into the list and AddRef; the Find's reference stays
                    // (as in the original).
                    let a = u.as_occupant().expect("AsOccupant null");
                    to_destroy.push(a);
                    std::mem::forget(u);
                }
            }
            let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()");
            nm.destroy_network_occupants(&to_destroy);
            let om = ctx().occupant_manager();
            om.release_occupant_list(&mut to_destroy);
            // Clears the local list without releasing the references.
            for a in to_destroy.drain(..) {
                std::mem::forget(a);
            }
        }
        for u in done.drain(..) {
            u.create_geometry(true);
            u.set_usable(false);
            u.release_path_info();
            u.set_usable(true);
            drop(u);
        }
        for o in occupants.drain(..) {
            drop(o);
        }
        self.base.solved_cells.borrow_mut().clear();
        self.set_128().borrow_mut().clear();
    }

    /// For each edge set on the network type, the neighbour in that direction is visited if it is not already in the visited list and has a cell with an occupant. It is recorded with its piece id, rotation, id and index.
    /// Propagation continues from the neighbour with depth + 1 while depth is below 4, provided either the current cell or the neighbour is not straight.
    pub fn propagate_from_cell(&self, cell: &CacheCellInfo, depth: i32) {
        let t = self.base.network_type() as usize;
        let straight = is_straight_cell(cell, t);
        for e in 0..4usize {
            if !cell.neighborhoods[t].has_connection_on_edge(e.trunc::<i32>()) {
                continue;
            }
            let nx = (cell.x().cast_signed()).wrapping_add(K_NEXT_X[e]);
            let nz = (cell.z().cast_signed()).wrapping_add(K_NEXT_Z[e]);
            let nid = nx.wrapping_add(nz << 16).cast_unsigned();
            if self.base.solved_cells.borrow().iter().any(|s| s.cell == nid) {
                continue;
            }
            let Some(mut n) = self.base.copy_cell_info(nid) else { continue };
            let Some(occ) = n.occupant.clone() else { continue };
            let piece = occ.piece_id();
            let rot = occ.get_rotation_and_flip().trunc::<u8>();
            let idx = self.base.solved_cells.borrow().len().trunc::<i32>();
            n.solved_cell_id = idx;
            self.base.get_cell_info(nid, |c| c.solved_cell_id = idx);
            self.base.solved_cells.borrow_mut().push(SolvedCell {
                id: piece.cast_unsigned(),
                rotation: rot,
                cell: nid,
            });
            if depth < 4 || !straight || !is_straight_cell(&n, t) {
                self.propagate_from_cell(&n, depth + 1);
            }
        }
    }

    /// Propagates from depth 0 for each solved cell that was already present on entry, in order. Cells added during the walk are not propagated from here.
    pub fn propagate_solved_cells_for_smoothing(&self) {
        let n = self.base.solved_cells.borrow().len().trunc::<i32>();
        if n <= 0 {
            return;
        }
        for i in 0..n.wrap::<usize>() {
            let id = self.base.solved_cells.borrow()[i].cell;
            if let Some(c) = self.base.copy_cell_info(id) {
                self.propagate_from_cell(&c, 0);
            }
        }
    }

    /// Returns 1 if the cell has an underground occupant, or an underground connection of the same network type; otherwise 0. The lookup result is released.
    pub fn test_for_auto_connect_occupant(&self, this: &dyn UndergroundNetworkToolVirtuals, x: i32, z: i32) -> i32 {
        let iid = this.network_gziid();
        if Self::find_underground_occupant(x, z, iid).is_none() {
            let kind = this.network_gziid();
            if Self::find_underground_connection_occupant(x, z, kind).is_none() {
                return 0;
            }
        }
        1
    }
}

fn _uses(_: &UndergroundConnectionOccupant) {}

/// A PipeTool or SubwayTool as the vtable of UndergroundNetworkTool sees it: the
/// UndergroundNetworkTool part and the subclass's own slots (83, 84).
pub trait UndergroundToolObject: UndergroundNetworkToolVirtuals {
    fn underground(&self) -> &UndergroundNetworkTool;
}

/// Overrides for the underground tool's trait slots (16, 17, 56 to 67, 69, 71 to 73, 75 to 82), which the pipe and subway tools inherit. Slots 3, 4 and 46 are reached through the tools' own network-tool interface.
/// Without these overrides, the base tool's terrain-height update and smoothing ran for pipes on surface terrain, digging a trench under every pipe.
/// When the tool is dropped, the base tool's implementations run again.
pub struct UndergroundNetworkToolHooks {
    pub tool: Weak<dyn UndergroundToolObject>,
}

impl UndergroundNetworkToolHooks {
    fn on<R>(&self, f: impl FnOnce(&UndergroundNetworkTool, &dyn UndergroundNetworkToolVirtuals) -> R) -> Option<R> {
        let t = self.tool.upgrade()?;
        let this: &dyn UndergroundNetworkToolVirtuals = &*t;
        Some(f(t.underground(), this))
    }
}

impl NetworkToolHooks for UndergroundNetworkToolHooks {
    /// Clears the cell previews.
    fn clear_cell_previews(&self, tool: &NetworkTool) {
        self.on(|u, _| u.clear_cell_previews()).unwrap_or_else(|| tool.clear_cell_previews());
    }
    /// Empty: there are no occupant highlights to clear.
    fn clear_occupant_highlights(&self, tool: &NetworkTool) {
        self.on(|u, _| u.clear_occupant_highlights()).unwrap_or_else(|| tool.clear_occupant_highlights());
    }
    /// Creates a network occupant. Returns no value; the boolean result is not read.
    fn create_network_occupant(
        &self,
        tool: &NetworkTool,
        cell: &mut CacheCellInfo,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        corners: &mut [[f32; 3]; 4],
        clsid: u32,
    ) -> bool {
        match self.tool.upgrade() {
            Some(t) => {
                t.underground().create_network_occupant(&*t, cell, Some(out), corners, clsid);
                true
            }
            None => tool.create_network_occupant(cell, out, corners, clsid),
        }
    }
    /// Inserts occupants for the solved cells.
    fn insert_occupants_for_solved_cells(
        &self,
        tool: &NetworkTool,
        cells: &mut Vec<SolvedCell>,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        preview_only: bool,
    ) {
        match self.tool.upgrade() {
            Some(t) => {
                t.underground().insert_occupants_for_solved_cells(&*t, cells, list, preview_only);
            }
            None => tool.insert_occupants_for_solved_cells(cells, list, preview_only),
        }
    }
    /// Whether tiles can be supported on the terrain.
    fn can_tiles_be_supported_on_terrain(&self, tool: &NetworkTool, network_type: u32) -> bool {
        self.on(|u, _| u.can_tiles_be_supported_on_terrain(network_type))
            .unwrap_or_else(|| tool.can_tiles_be_supported_on_terrain(network_type))
    }
    /// Empty: an underground network never moves the surface terrain.
    fn update_terrain_heights(&self, tool: &NetworkTool, changed: &mut Vec<u32>) {
        if self.on(|u, _| u.update_terrain_heights(changed)).is_none() {
            tool.update_terrain_heights(changed);
        }
    }
    /// Adds a cell preview. The cell is handed over as a copy, so the occupant-insert result written to it is copied back into the cache.
    fn add_cell_preview(&self, tool: &NetworkTool, cell: &CacheCellInfo, solved: &SolvedCell) {
        let Some(t) = self.tool.upgrade() else { return tool.add_cell_preview(cell, solved) };
        let mut c = cell.clone();
        t.underground().add_cell_preview(&*t, &mut c, solved);
        let b = c.byte_at(0x5c);
        if b != cell.byte_at(0x5c) {
            let id = c.x().wrapping_add(c.z() << 16);
            tool.get_cell_info(id, |cc| cc.set_byte_at(0x5c, b));
        }
    }
    /// Updates occupant highlights for the given count and returns the resulting count.
    fn update_occupant_highlights(&self, tool: &NetworkTool, count: i32) -> i32 {
        self.on(|u, _| u.update_occupant_highlights(count)).unwrap_or_else(|| tool.update_occupant_highlights(count))
    }
    /// Empty.
    fn destroy_hilighted_occupants(&self, tool: &NetworkTool) {
        self.on(|u, _| u.destroy_hilighted_occupants()).unwrap_or_else(|| tool.destroy_hilighted_occupants());
    }
    /// Whether bridges are allowed.
    fn allow_bridges(&self, tool: &NetworkTool) -> bool {
        self.on(|u, _| u.allow_bridges()).unwrap_or_else(|| tool.allow_bridges())
    }
    /// Whether tunnels are allowed.
    fn allow_tunnels(&self, tool: &NetworkTool) -> bool {
        self.on(|u, _| u.allow_tunnels()).unwrap_or_else(|| tool.allow_tunnels())
    }
    /// Whether the network is stopped by water.
    fn is_stopped_by_water(&self, tool: &NetworkTool) -> bool {
        self.on(|u, _| u.is_stopped_by_water()).unwrap_or_else(|| tool.is_stopped_by_water())
    }
    /// Whether the tool should auto-connect.
    fn should_auto_connect(&self, tool: &NetworkTool) -> bool {
        self.on(|u, _| u.should_auto_connect()).unwrap_or_else(|| tool.should_auto_connect())
    }
    /// Reports whether the cell at x, z has an underground occupant or connection of this network type.
    fn test_for_auto_connect_occupant(&self, tool: &NetworkTool, x: i32, z: i32) -> bool {
        self.on(|u, this| u.test_for_auto_connect_occupant(this, x, z) != 0)
            .unwrap_or_else(|| tool.test_for_auto_connect_occupant(x, z))
    }
    /// Empty: no reserved tiles are checked.
    fn check_for_reserved_tiles(&self, tool: &NetworkTool, count: &mut i32, network_type: u32, skip_steps: bool) {
        if self.on(|u, _| u.check_for_reserved_tiles(count, network_type, skip_steps)).is_none() {
            tool.check_for_reserved_tiles(count, network_type, skip_steps);
        }
    }
    /// Checks for good terrain.
    fn check_for_good_terrain(&self, tool: &NetworkTool, count: &mut i32) {
        if self.on(|u, _| u.check_for_good_terrain(count)).is_none() {
            tool.check_for_good_terrain(count);
        }
    }
    /// Begins placement.
    fn start_placing(&self, tool: &NetworkTool) {
        self.on(|u, this| u.start_placing(this)).unwrap_or_else(|| tool.start_placing());
    }
    /// Creates cell info for the current placement tiles.
    fn create_cell_infos_for_current_placement_tiles(&self, tool: &NetworkTool, network_type: u32) {
        self.on(|u, _| u.create_cell_infos_for_current_placement_tiles(network_type))
            .unwrap_or_else(|| tool.create_cell_infos_for_current_placement_tiles(network_type));
    }
    /// Returns the network vertex height.
    fn get_network_vertex_ht(&self, tool: &NetworkTool, vert: i32) -> f32 {
        self.on(|u, _| u.get_network_vertex_ht(vert)).unwrap_or_else(|| tool.get_network_vertex_ht(vert))
    }
    /// Converts a terrain height into the network height.
    fn get_network_height_for_terrain_height(&self, tool: &NetworkTool, h: f32) -> f32 {
        self.on(|u, _| u.get_network_height_for_terrain_height(h))
            .unwrap_or_else(|| tool.get_network_height_for_terrain_height(h))
    }
    /// Propagates solved cells for smoothing.
    fn propagate_solved_cells_for_smoothing(&self, tool: &NetworkTool) {
        self.on(|u, _| u.propagate_solved_cells_for_smoothing())
            .unwrap_or_else(|| tool.propagate_solved_cells_for_smoothing());
    }
    /// Inserts range constraints for a cell.
    fn insert_range_constraints_for_cell(&self, tool: &NetworkTool, cell: u32) {
        self.on(|u, _| u.insert_range_constraints_for_cell(cell))
            .unwrap_or_else(|| tool.insert_range_constraints_for_cell(cell));
    }
    /// Empty: no plane constraint is applied to regular cells.
    fn apply_plane_constraint_to_regular_cells(&self, tool: &NetworkTool, portions: &mut Vec<ImmovablePortion>) {
        if self.on(|u, _| u.apply_plane_constraint_to_regular_cells(portions)).is_none() {
            tool.apply_plane_constraint_to_regular_cells(portions);
        }
    }
    /// Inserts network-specific constraints for a cell.
    fn insert_network_specific_constraints_for_cell(&self, tool: &NetworkTool, cell: u32) {
        self.on(|u, _| u.insert_network_specific_constraints_for_cell(cell))
            .unwrap_or_else(|| tool.insert_network_specific_constraints_for_cell(cell));
    }
    /// Reloads network-specific info for an id.
    fn reload_network_specific_info(&self, tool: &NetworkTool, id: u32) {
        self.on(|u, _| u.reload_network_specific_info(id)).unwrap_or_else(|| tool.reload_network_specific_info(id));
    }
    /// Sets quad triangles to draw.
    fn set_quad_triangles_to_draw(
        &self,
        tool: &NetworkTool,
        occ: &Rc<dyn NetworkOccupantInterface>,
        nb: &TileNeighborhoodCompact,
    ) {
        self.on(|u, _| u.set_quad_triangles_to_draw(&**occ, nb))
            .unwrap_or_else(|| tool.set_quad_triangles_to_draw(&**occ, nb));
    }
}

#[cfg(test)]
mod tests_underground_hooks;
