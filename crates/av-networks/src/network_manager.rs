//! The struct keeps its members in their original order, with the offset of each documented.
//! Implemented so far: the interface lookup, Release, Init, `DoMessage`, Read/Write, the intersection pieces, `CreateConnectionNode`, `AutoconnectLotNodes` and `AddToRetrofitList`.

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::libcxx::UnorderedMultiMap;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};

use crate::network_placement_utils::NetworkORFilter;
use crate::network_tool::{NETWORK_RULES_RES_KEY, NETWORK_TYPE_NAMES, RulesIni, SolvedCell};
use framework::cast::*;

/// The ini sections Reload enumerates, in order.
pub const SECTION_TEXTURE_REMAPPING: &str = "Texture remapping";
pub const SECTION_SHADOW_REMAPPING: &str = "Shadow remapping";
pub const SECTION_SHADOW_EDGE_REMAPPING: &str = "Shadow edge remapping";
pub const SECTION_UK_PATH_REMAPPING: &str = "UK path remapping";

/// Scanf-style formats used by the texture remap entry callbacks.
const FMT_TEXTURE_REMAP: &[u8] = b" %lx , %lx , %lx , %lx , %d , %d , %d , %lx";
const FMT_SHADOW_EDGE_REMAP: &[u8] = b" %64[^, ] , %lx , %lx , %lx , %d , %d";
const FMT_PATH_REMAP: &[u8] = b" %lx , %lx , %lx , %lx";

/// One flag bit per network type (`1 << type`), for the 13 types.
pub const K_FLAG_FOR_NETWORK_TYPE: [u32; 13] =
    [0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x200, 0x400, 0x800, 0x1000];
/// Network-flag mask for each of the three occupant classes checked when destroying network occupants.
pub const K_NETWORK_CLASSES: [u32; 3] = [0x1f4f, 0x10, 0x80];
/// Resolver type for each class: road, pipe, subway.
pub const K_RESOLVER_TYPE_FOR_CLASS: [u32; 3] = [0, 4, 7];

/// The notifications removed from the global message service on shutdown, in order.
pub const NETWORK_MANAGER_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::ViewChanged,
    msg::TerrainEditA,
    msg::LongTerrainOperationBegin,
    msg::SeaportRebuildWaterMap,
    msg::WaterSurfaceDisplay,
    msg::CityPostInit,
    msg::CityPreShutdown,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::NightEnded,
    msg::NightStarted,
];

/// Occupant type filter used when looking up occupants for a view rotation change.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const DO_VIEW_ROTATION_OCCUPANT_TYPE: u32 = -948781160i32 as u32;
/// `cRefreshBridgeModels::Go`: the network flag it tests and the occupant message it posts
/// (-1712385723).
pub const REFRESH_BRIDGE_NETWORK_FLAG: u32 = 0x40000;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const REFRESH_BRIDGE_MESSAGE: u32 = -1712385723i32 as u32;

/// Texture remap entry (24 bytes), the element type of the texture and shadow remap tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureRemapEntry {
    /// The value that `id & mask` must equal.
    pub value: u32,
    /// The bits of the ID that are compared.
    pub mask: u32,
    /// Added to the kept bits (0 in a shadow entry: look the edges up).
    pub base: u32,
    /// The bits of the ID kept.
    pub keep: u32,
    /// The bits of the ID subtracted.
    pub sub: u32,
    /// Turn in bits 0..1, and flip in bit 7 (the turn is mirrored).
    pub rotation: u8,
    /// Keep mapping after a match.
    pub chain: u8,
}

/// Shadow remap entry keyed by edges: the value of the edges multimap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowRemapByEdgesEntry {
    /// The network type (index of kNetworkTypeNames).
    pub network_type: u32,
    /// Added to the kept bits.
    pub add: u32,
    /// The bits of the ID kept.
    pub mask: u32,
    /// The turn byte written to the out parameter.
    pub rotation: u8,
}

/// Path remap entry (16 bytes), the element type of the path remap table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PathRemapEntry {
    pub value: u32,
    pub mask: u32,
    pub add: u32,
    pub keep: u32,
}

/// The network manager. Implements the `NetworkManagerInterface`, message-target and serializable interfaces.
pub struct NetworkManager {
    /// Self handle: `target` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// Reference count.
    pub ref_count: Cell<u32>,
    /// Plain-data state, see [`NetworkManagerState`].
    pub(crate) st: RefCell<NetworkManagerState>,
    /// A list of network occupants (Shutdown releases them).
    pub network_occupants: RefCell<Vec<Rc<dyn NetworkOccupantInterface>>>,
    /// An unordered multimap from unsigned to `ShadowRemapByEdgesEntry` (`max_load_factor` = 1.0).
    pub shadow_edge_remaps: RefCell<UnorderedMultiMap<u32, ShadowRemapByEdgesEntry>>,
    /// A list of `TextureRemapEntry`, the remaps applied to textures.
    pub texture_remaps: RefCell<Vec<TextureRemapEntry>>,
    /// A list of `TextureRemapEntry`, the remaps applied to shadows.
    pub shadow_remaps: RefCell<Vec<TextureRemapEntry>>,
    /// A list of `PathRemapEntry`.
    pub path_remaps: RefCell<Vec<PathRemapEntry>>,
    /// A list of occupants, the removals queued while `queue_removals_on` is set (each one held by
    /// its own reference).
    pub queued_removals: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    /// A list of network occupants, the retrofit list (each one held by its own reference).
    pub retrofit_list: RefCell<Vec<Rc<dyn NetworkOccupantInterface>>>,
    /// A list of construction crews (each one held by its own reference).
    pub crews: RefCell<Vec<Rc<NetworkConstructionCrew>>>,
    /// The 13 network tools, by network type.
    pub tools: RefCell<[Option<Rc<dyn NetworkToolInterface>>; 13]>,
}

/// Plain-data state of [`NetworkManager`], kept behind one `RefCell` (`Send + Sync`, no handles).
#[derive(Clone, Debug)]
pub(crate) struct NetworkManagerState {
    /// Init done.
    pub(crate) inited: bool,
    /// `MapPath` enabled (Init sets it).
    pub(crate) path_remap_enabled: bool,
    /// Used by `DoMessage` and Init.
    pub(crate) dirty_rect_pending: bool,
    /// A rect the constructor sets to {`INT_MAX`, `INT_MAX`, -1, -1} (`DoMessage`).
    pub(crate) dirty_rect: [i32; 4],
    /// Flag for queuing removals.
    pub(crate) queue_removals_on: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<NetworkManagerState>();
};

impl NetworkManager {
    #[inline]
    pub(crate) fn inited_get(&self) -> bool {
        self.st.borrow().inited
    }
    #[inline]
    pub(crate) fn inited_set(&self, v: bool) {
        self.st.borrow_mut().inited = v;
    }
    #[inline]
    pub(crate) fn path_remap_enabled_get(&self) -> bool {
        self.st.borrow().path_remap_enabled
    }
    #[inline]
    pub(crate) fn path_remap_enabled_set(&self, v: bool) {
        self.st.borrow_mut().path_remap_enabled = v;
    }
    #[inline]
    pub(crate) fn dirty_rect_pending_get(&self) -> bool {
        self.st.borrow().dirty_rect_pending
    }
    #[inline]
    pub(crate) fn dirty_rect_pending_set(&self, v: bool) {
        self.st.borrow_mut().dirty_rect_pending = v;
    }
    #[inline]
    pub(crate) fn dirty_rect_get(&self) -> [i32; 4] {
        self.st.borrow().dirty_rect
    }
    #[inline]
    pub(crate) fn dirty_rect_set(&self, v: [i32; 4]) {
        self.st.borrow_mut().dirty_rect = v;
    }
    #[inline]
    pub(crate) fn queue_removals_on_get(&self) -> bool {
        self.st.borrow().queue_removals_on
    }
    #[inline]
    pub(crate) fn queue_removals_on_set(&self, v: bool) {
        self.st.borrow_mut().queue_removals_on = v;
    }
}

impl NetworkManager {
    /// Initialises every member without loading the rules: counts and flags 0, the rect {`INT_MAX`, `INT_MAX`, -1, -1}, every container empty.
    pub fn blank() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            st: RefCell::new(NetworkManagerState {
                inited: false,
                path_remap_enabled: false,
                dirty_rect_pending: false,
                dirty_rect: [i32::MAX, i32::MAX, -1, -1],
                queue_removals_on: false,
            }),

            network_occupants: RefCell::new(Vec::new()),
            shadow_edge_remaps: RefCell::new(UnorderedMultiMap::new()),
            texture_remaps: RefCell::new(Vec::new()),
            shadow_remaps: RefCell::new(Vec::new()),
            path_remaps: RefCell::new(Vec::new()),
            queued_removals: RefCell::new(Vec::new()),
            retrofit_list: RefCell::new(Vec::new()),
            crews: RefCell::new(Vec::new()),
            tools: RefCell::new(Default::default()),
        })
    }

    /// Creates a manager with [`Self::blank`], then reloads the rules via [`Self::reload`].
    pub fn new() -> Rc<Self> {
        let m = Self::blank();
        m.reload();
        m
    }

    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|m| m as TargetRef)
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref_impl(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Appends a texture mapping {value, mask, base, keep, sub, rotation, chain} to the texture remap table.
    #[allow(clippy::too_many_arguments)]
    pub fn add_texture_mapping(
        &self,
        value: u32,
        mask: u32,
        base: u32,
        keep: u32,
        rotation: u8,
        chain: bool,
        sub: u32,
    ) {
        self.texture_remaps.borrow_mut().push(TextureRemapEntry {
            value,
            mask,
            base,
            keep,
            sub,
            rotation,
            chain: u8::from(chain),
        });
    }

    /// Appends a mapping of the same shape to the shadow remap table.
    #[allow(clippy::too_many_arguments)]
    pub fn add_shadow_mapping(&self, value: u32, mask: u32, base: u32, keep: u32, rotation: u8, chain: bool, sub: u32) {
        self.shadow_remaps.borrow_mut().push(TextureRemapEntry {
            value,
            mask,
            base,
            keep,
            sub,
            rotation,
            chain: u8::from(chain),
        });
    }

    /// Empties the four remap tables, then, if the network rules ini can be opened as a resource, reads its four sections into them (see [`Self::reload_from_ini`]).
    /// Returns nothing.
    pub fn reload(&self) {
        self.clear_remaps();
        if let Some(file) = ::av_lib::utility::get_resource_file(&NETWORK_RULES_RES_KEY, false) {
            let ini = ini_from_file(&file);
            self.enum_remap_sections(&ini);
        }
        // The file's Release is the Rc drop.
    }

    /// Reload with the ini already open (the part after `GetResourceAsFile`).
    pub fn reload_from_ini(&self, ini: &dyn RulesIni) {
        self.clear_remaps();
        self.enum_remap_sections(ini);
    }

    /// The start of Reload: `texture_remaps` is cleared, `shadow_remaps` is cleared, the multimap
    /// is cleared, and `path_remaps` is cleared.
    fn clear_remaps(&self) {
        self.texture_remaps.borrow_mut().clear();
        self.shadow_remaps.borrow_mut().clear();
        self.shadow_edge_remaps.borrow_mut().clear();
        self.path_remaps.borrow_mut().clear();
    }

    fn enum_remap_sections(&self, ini: &dyn RulesIni) {
        ini.enum_entries(SECTION_TEXTURE_REMAPPING, &mut |k, v| add_texture_remap_entry_callback(k, v, self));
        ini.enum_entries(SECTION_SHADOW_REMAPPING, &mut |k, v| add_shadow_remap_entry_callback(k, v, self));
        ini.enum_entries(SECTION_SHADOW_EDGE_REMAPPING, &mut |k, v| {
            add_shadow_remap_by_edges_entry_callback(k, v, self);
        });
        ini.enum_entries(SECTION_UK_PATH_REMAPPING, &mut |k, v| add_path_remap_entry_callback(k, v, self));
    }

    /// Only after init: clears the init flag, releases and empties the occupant list and the retrofit list, releases the 13 tools, then removes the 11 notifications from the global message service (when present). Returns true.
    pub fn shutdown_impl(&self) -> bool {
        if !self.inited_get() {
            return true;
        }
        self.inited_set(false);
        let occs = std::mem::take(&mut *self.network_occupants.borrow_mut());
        drop(occs);
        let list = std::mem::take(&mut *self.retrofit_list.borrow_mut());
        drop(list);
        let tools: Vec<_> = self.tools.borrow_mut().iter_mut().map(Option::take).collect();
        drop(tools);
        let Some(ms2) = sl_ms2() else { return true };
        // Unlike the original game, during Drop there is no Rc left to name the target; the MS2
        // holds one while it is registered, so a dropped manager has nothing to remove.
        if let Some(t) = self.target() {
            NETWORK_MANAGER_NOTIFICATIONS.remove(&*ms2, &t);
        }
        true
    }

    /// Returns the tool for a network type: none for types above 12; when `create` is false the stored tool, otherwise a new tool of that type.
    pub fn network_tool(&self, ty: NetworkManager_eNetworkType, create: bool) -> Option<Rc<dyn NetworkToolInterface>> {
        if ty.0 > 12 {
            return None;
        }
        if !create {
            return self.tools.borrow()[ty.0 as usize].clone();
        }
        Some(new_network_tool(ty))
    }

    /// While removals are queued, each occupant is reference-counted onto the removal queue.
    /// Otherwise, for each of the three classes, the network occupants whose network flag matches the class mask are collected. When there are some, the stored tool for that class's resolver type is reference-counted (if present), initialised, used to destroy and resolve the collected occupants, shut down and released. A null tool is not guarded against.
    /// The references in the collected vector are dropped when it goes out of scope, so nothing leaks.
    pub fn destroy_network_occupants_impl(&self, occupants: &[Rc<dyn OccupantInterface>]) {
        if self.queue_removals_on_get() {
            let mut q = self.queued_removals.borrow_mut();
            for o in occupants {
                q.push(o.clone());
            }
            return;
        }
        for (i, &class) in K_NETWORK_CLASSES.iter().enumerate() {
            let mut v: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
            for o in occupants {
                if let Some(n) = o.as_network_occupant()
                    && n.get_network_flag() & class != 0
                {
                    v.push(n.clone());
                }
            }
            if !v.is_empty() {
                let tool = self.network_tool(NetworkManager_eNetworkType(K_RESOLVER_TYPE_FOR_CLASS[i]), false);
                let Some(tool) = tool else { continue };
                tool.init();
                tool.destroy_occupants_and_resolve(&v);
                tool.shutdown();
            }
        }
    }

    /// When the queueing flag turns off with removals pending, the queue is sorted by address, duplicates are dropped (releasing their extra references), the queue is emptied, and the list is passed to `destroy_network_occupants` and then to the occupant manager's release call (no null check).
    pub fn queue_removals_impl(&self, on: bool) {
        if self.queue_removals_on_get() == on {
            return;
        }
        self.queue_removals_on_set(on);
        if on || self.queued_removals.borrow().is_empty() {
            return;
        }
        let mut q = std::mem::take(&mut *self.queued_removals.borrow_mut());
        let addr = |o: &Rc<dyn OccupantInterface>| Rc::as_ptr(o).cast::<u8>() as usize;
        framework::libcxx::sort(&mut q, |a, b| addr(a) < addr(b));
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let mut last = 0usize;
        for o in q {
            if addr(&o) != last {
                last = addr(&o);
                list.push(o);
            }
            // A repeat is Released: the Rc drops here.
        }
        self.destroy_network_occupants_impl(&list);
        let om = ctx().occupant_manager();
        om.release_occupant_list(&mut list);
    }

    /// Maps a preview texture ID, updating the rotation byte.
    pub fn map_preview_texture_impl(&self, mut id: u32, rot: &mut u8) -> u32 {
        for e in self.texture_remaps.borrow().iter() {
            if e.mask & id == e.value {
                id = e.base.wrapping_add(e.keep & id).wrapping_sub(id & e.sub);
                *rot = apply_rotation(e.rotation, *rot);
                if e.chain == 0 {
                    return id;
                }
            }
        }
        id
    }

    /// A matching entry with base 0 looks up the edges multimap by `edges`: the first node (list order) whose network-type flag equals `flags & 0x304` gives the ID and the rotation byte; with none the entry is skipped.
    pub fn map_shadow_texture_impl(&self, mut id: u32, rot: &mut u8, flags: u32, edges: u32) -> u32 {
        for e in self.shadow_remaps.borrow().iter() {
            if e.mask & id != e.value {
                continue;
            }
            if e.base == 0 {
                let map = self.shadow_edge_remaps.borrow();
                let Some(m) =
                    map.get_all(&edges).find(|m| K_FLAG_FOR_NETWORK_TYPE[m.network_type as usize] == flags & 0x304)
                else {
                    continue;
                };
                id = (id & m.mask).wrapping_add(m.add);
                *rot = m.rotation;
            } else {
                id = (e.keep & id).wrapping_add(e.base).wrapping_sub(id & e.sub);
            }
            *rot = apply_rotation(e.rotation, *rot);
            if e.chain == 0 {
                return id;
            }
        }
        id
    }

    /// When the path-mapping flag is set, the first matching path entry gives `(id & keep) + add`.
    pub fn map_path_impl(&self, id: u32) -> u32 {
        if !self.path_remap_enabled_get() {
            return id;
        }
        match self.path_remaps.borrow().iter().find(|e| e.mask & id == e.value) {
            Some(e) => (id & e.keep).wrapping_add(e.add),
            None => id,
        }
    }

    /// Appends the crew to the registered-crews list and takes a reference (a null crew is not guarded against).
    pub fn register_construction_crew_impl(&self, crew: Option<&Rc<NetworkConstructionCrew>>) {
        let crew = crew.expect("RegisterConstructionCrew(null): the original crashes on AddRef");
        self.crews.borrow_mut().push(crew.clone());
    }

    /// Removes the first entry equal to the crew pointer and releases its reference.
    pub fn unregister_construction_crew_impl(&self, crew: Option<&Rc<NetworkConstructionCrew>>) {
        let p = crew.map_or(std::ptr::null(), |c| Rc::as_ptr(c).cast::<u8>());
        let removed = {
            let mut v = self.crews.borrow_mut();
            v.iter().position(|c| Rc::as_ptr(c).cast::<u8>() == p).map(|i| v.remove(i))
        };
        drop(removed);
    }

    /// On a real change and with an occupant manager available, every occupant of the rotation-filter type that is a network occupant is marked as needing a lighting update; each found occupant is released.
    pub fn do_view_rotation_change(&self, from: i32, to: i32) {
        if from == to {
            return;
        }
        let Some(om) = ctx().try_occupant_manager() else { return };
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_b_box(&mut list, None, None, DO_VIEW_ROTATION_OCCUPANT_TYPE, u32::MAX);
        for o in list {
            if let Some(n) = o.as_network_occupant() {
                n.mark_lighting_update_needed();
            }
        }
    }

    /// Turns the old intersection pieces in the retrofit list into the new ones. Returns at once when the list is empty.
    /// The occupant manager is read once, before the loop, without a null check, and a network occupant filter for type 8015 is created. For each listed occupant (in list order, including ones appended during the loop) that reports it needs retrofitting: collect its intersection pieces; take the first occupant in its origin cell (via the filter), look up that occupant's path ID override in the old-to-new piece table, and read its rotation as `r`.
    /// On a hit, two passes over the pieces: the first finds the minimum rotated offset on each axis (from 0); the second sets each piece's ID to `new + ((u - min_u) << 8) + ((v - min_v) << 4)`. A piece that is a pre-built-model network occupant gets a model added from the exemplar {0x6534284a, 0xa8434037, id} when the resource manager has it, at offset `r & 3`. Then its path ID override is cleared, its quad draw is set to (id, r), the network flags 0x2000000 and 0x4000000 are cleared and 0x8000000 is set, its retrofit flag is cleared, and the piece is sent message 0x99ef1145 with 0. The list is cleared at the end.
    /// No road tool is created for this step: a temporary tool would only be built and released without any effect, so it is omitted. The references are Rc clones: listed occupants and pieces drop when the vectors do, rather than one by one in the loop. Pieces whose ID is not in the table are freed here.
    pub fn retrofit(&self) {
        if self.retrofit_list.borrow().is_empty() {
            return;
        }
        let om = ctx().try_occupant_manager();
        let filter: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(ROAD_LIKE_NETWORK_FLAGS);
        let mut i = 0;
        loop {
            let Some(n) = self.retrofit_list.borrow().get(i).cloned() else { break };
            i += 1;
            if !n.check_for_retrofit() {
                continue;
            }
            let mut pieces: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            NetworkManagerInterface::get_all_intersection_pieces(self, Some(&n), &mut pieces, None, None);
            let (mut ox, mut oz) = (0i32, 0i32);
            if !n.get_complex_piece_origin(&mut ox, &mut oz) {
                continue;
            }
            let om = om.as_ref().expect("SL::spOccupantManager null: the original crashes");
            let mut first: Option<Rc<dyn OccupantInterface>> = None;
            if !om.get_first_occupant_by_standard_city_cell_filter(&mut first, ox, oz, Some(&filter)) {
                continue;
            }
            let first = first.expect("GetFirstOccupantByStandardCityCell true with null: the original crashes on QI");
            let origin = first
                .as_network_occupant()
                .expect("Retrofit: the origin is no cISC4NetworkOccupant (the original does not test the QI)");
            let old = origin.get_path_id_override().cast_unsigned();
            let rot = origin.get_rotation_and_flip().trunc::<u8>();
            let Some(&(_, new_base)) = K_OLD_INTX_PIECE_TO_NEW_INTX_PIECE.iter().find(|(o, _)| *o == old) else {
                continue;
            };
            let (mut min_u, mut min_v) = (0i32, 0i32);
            for p in &pieces {
                let (u, v) = retrofit_piece_offset(&**p, ox, oz, rot);
                min_u = min_u.min(u);
                min_v = min_v.min(v);
            }
            for p in &pieces {
                let pn = p
                    .as_network_occupant()
                    .expect("Retrofit: a piece is no cISC4NetworkOccupant (the original does not test the QI)");
                let (mut x, mut z) = (0u32, 0u32);
                pn.get_occupied_cell(&mut x, &mut z);
                let (u, v) =
                    rotate_retrofit_offset((x.cast_signed()).wrapping_sub(ox), (z.cast_signed()).wrapping_sub(oz), rot);
                let pre_built = qi_pre_built_model(p);
                let id = ((v.wrapping_sub(min_v) << 4)
                    .wrapping_add((u.wrapping_sub(min_u) << 8).wrapping_add(new_base.cast_signed())))
                .cast_unsigned();
                if let Some(pb) = pre_built {
                    let key = PersistResourceKey {
                        type_id: RETROFIT_MODEL_TYPE,
                        group_id: RETROFIT_MODEL_GROUP,
                        instance_id: id,
                    };
                    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null: the original crashes");
                    if let Some(res) = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR) {
                        let ex = res
                            .role::<dyn ResExemplarInterface>()
                            .unwrap_or_else(|| panic!("SL::spRM GetResource(0xa52160f5) is no cISCResExemplar"));
                        pb.add_model(Some(&ex), &RETROFIT_POS_OFFSET, rot & 3);
                        drop(ex);
                    }
                }
                pn.set_path_id_override(0);
                pn.set_quad_draw(id, rot);
                pn.clear_network_flag(0x200_0000);
                pn.clear_network_flag(0x400_0000);
                pn.set_network_flag(0x800_0000);
                pn.set_retrofit_flag(false);
                p.post_occupant_message(RETROFIT_PIECE_MESSAGE, 0);
            }
        }
        self.retrofit_list.borrow_mut().clear();
        drop(filter);
    }
}

/// Old-to-new intersection piece ID pairs {old, new}, 11 entries.
pub const K_OLD_INTX_PIECE_TO_NEW_INTX_PIECE: [(u32, u32); 11] = [
    (0x0201_0000, 0x0c00_0000),
    (0x0201_0100, 0x0c00_1000),
    (0x0201_0200, 0x0c00_2000),
    (0x0201_0300, 0x0c00_3000),
    (0x0201_1000, 0x0c00_4000),
    (0x0201_1100, 0x0c00_5000),
    (0x0201_1200, 0x0c00_6000),
    (0x0201_2000, 0x0c00_8000),
    (0x0201_2100, 0x0c00_9000),
    (0x0201_2200, 0x0c00_a000),
    (0x0201_2300, 0x0c00_b000),
];
/// Position offset used when adding retrofit models: zero on all three axes.
pub const RETROFIT_POS_OFFSET: [f32; 3] = [0.0, 0.0, 0.0];
/// Retrofit's exemplar key (`0xa84340376534284a`: type 0x6534284a, group 0xa8434037).
pub const RETROFIT_MODEL_TYPE: u32 = 0x6534_284a;
pub const RETROFIT_MODEL_GROUP: u32 = 0xa843_4037;
/// Retrofit: `PostOccupantMessage(0x99ef1145, 0)` on each retrofitted piece.
pub const RETROFIT_PIECE_MESSAGE: u32 = <msg::OccupantChanged as MessageId>::ID;

/// Trait for a network occupant with a pre-built model: the retrofit step queries for it and calls `add_model` on the result. The object holding the pre-built model answers that query with it.
pub trait PreBuiltModelOccupant {
    /// Adds a model from the exemplar at the given offset and rotation.
    fn add_model(&self, exemplar: Option<&Rc<dyn ResExemplarInterface>>, offset: &[f32; 3], rotation_and_flip: u8);
    /// Recomputes the shear transform; the network tool calls it after querying for this type.
    fn recompute_shear_transform(&self) {
        unreachable!("RecomputeShearTransform: only the cSC4NetworkOccupantWithPreBuiltModel has it")
    }
    /// Reads the occupant's position into the given array; the network tool calls it after querying for this type.
    fn get_position(&self, _pos: &mut [f32; 3]) {
        unreachable!("GetPosition (slot 82): only the cSC4NetworkOccupantWithPreBuiltModel has it")
    }
    /// Adds a support model with the given ID, value and offset; called by the tool when inserting a network occupant.
    fn add_support_model(&self, _id: u32, _value: f32, _offset: [f32; 3]) {
        unreachable!("AddSupportModel: only the cSC4NetworkOccupantWithPreBuiltModel has it")
    }
}

// Concrete face of the pre-built model network occupant: querying for its class identifier returns the object itself.
framework::interface_id!(dyn PreBuiltModelOccupant = crate::network_occupant_with_pre_built_model::CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL);

/// The interface lookup `(0x49c1a034)` of a piece (the class IID of NetworkOccupantWithPreBuiltModel):
/// its concrete face.
fn qi_pre_built_model(occ: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn PreBuiltModelOccupant>> {
    framework::concrete_slot::role_of::<dyn PreBuiltModelOccupant, _>(occ)
}

/// Retrofit's first pass on a piece: QI(0xa821ef94) (no null test), `GetOccupiedCell` (slot 59) and
/// the rotated offset from the origin.
fn retrofit_piece_offset(p: &dyn OccupantInterface, ox: i32, oz: i32, rot: u8) -> (i32, i32) {
    let pn = p
        .as_network_occupant()
        .expect("Retrofit: a piece is no cISC4NetworkOccupant (the original does not test the QI)");
    let (mut x, mut z) = (0u32, 0u32);
    pn.get_occupied_cell(&mut x, &mut z);
    rotate_retrofit_offset((x.cast_signed()).wrapping_sub(ox), (z.cast_signed()).wrapping_sub(oz), rot)
}

/// Rotates a retrofit offset: a negative byte mirrors x; bit 2 negates both coordinates and bit 1 maps (a, b) to (b, -a).
pub fn rotate_retrofit_offset(dx: i32, dz: i32, rot: u8) -> (i32, i32) {
    let x = if (rot.cast_signed()) < 0 { dx.wrapping_neg() } else { dx };
    let (a, b) = if rot & 2 != 0 { (x.wrapping_neg(), dz.wrapping_neg()) } else { (x, dz) };
    if rot & 1 != 0 { (b, a.wrapping_neg()) } else { (a, b) }
}

/// The rotation rule of MapPreviewTexture/MapShadowTexture: a negative entry byte mirrors
/// (`entry + 8 - rot`), else `entry + rot`, kept to the bits 0x83.
fn apply_rotation(entry: u8, rot: u8) -> u8 {
    let v = if (entry.cast_signed()) < 0 { entry.wrapping_add(8).wrapping_sub(rot) } else { entry.wrapping_add(rot) };
    v & 0x83
}

/// `SL::spMS2` as the framework's message server.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Builds an ini reader over the given resource file.
fn ini_from_file(file: &Rc<dyn framework::file::FileInterface>) -> framework::ini::IniFile {
    framework::ini::IniFile::from_gz_file(file)
}

/// Creates a new tool object for the network type: pipe for 4, power line for 5, subway for 7, and a generic network tool for the others. Each is a separate reference-counted object.
fn new_network_tool(ty: NetworkManager_eNetworkType) -> Rc<dyn NetworkToolInterface> {
    match ty.0 {
        4 => crate::pipe_tool::PipeTool::new_rc(),
        5 => crate::power_line_tool::PowerLineTool::new(),
        7 => crate::subway_tool::SubwayTool::new_rc(),
        t => crate::network_tool::NetworkTool::new_rc(t),
    }
}

/// One value sscanf stored.
#[derive(Clone, Debug, PartialEq)]
enum Scanned {
    Int(i64),
    Str(Vec<u8>),
}

/// libc `sscanf` (macOS) for the three formats of the remap callbacks: white space in the format
/// skips any input white space; other bytes must match; `%lx` (strtoumax: an optional sign and
/// `0x`, clamped to u64) and `%d` (strtoimax, clamped to i64; the caller keeps the low 32 bits)
/// skip white space; `%64[^, ]` takes 1..=64 bytes other than ',' and ' ' without skipping.
/// Returns the conversions done (-1 when the input ends before the first one) and the values.
fn scan(input: &str, fmt: &[u8]) -> (i32, Vec<Scanned>) {
    let input = input.as_bytes();
    let input = &input[..input.iter().position(|&c| c == 0).unwrap_or(input.len())];
    let space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let (mut i, mut f) = (0usize, 0usize);
    let mut out = Vec::new();
    let done = |out: &Vec<Scanned>, eof: bool| if eof && out.is_empty() { -1 } else { out.len().trunc::<i32>() };
    while f < fmt.len() {
        let c = fmt[f];
        if space(c) {
            while i < input.len() && space(input[i]) {
                i += 1;
            }
            f += 1;
            continue;
        }
        if c != b'%' {
            if i >= input.len() {
                return (done(&out, true), out);
            }
            if input[i] != c {
                return (done(&out, false), out);
            }
            i += 1;
            f += 1;
            continue;
        }
        f += 1;
        if fmt[f..].starts_with(b"64[^, ]") {
            f += 7;
            if i >= input.len() {
                return (done(&out, true), out);
            }
            let start = i;
            while i < input.len() && i - start < 64 && input[i] != b',' && input[i] != b' ' {
                i += 1;
            }
            if i == start {
                return (done(&out, false), out);
            }
            out.push(Scanned::Str(input[start..i].to_vec()));
            continue;
        }
        let hex = if fmt[f..].starts_with(b"lx") {
            f += 2;
            true
        } else {
            f += 1; // 'd'
            false
        };
        while i < input.len() && space(input[i]) {
            i += 1;
        }
        if i >= input.len() {
            return (done(&out, true), out);
        }
        let at = |k: usize| input.get(k).copied().unwrap_or(0);
        let neg = input[i] == b'-';
        let mut j = i;
        if matches!(input[j], b'+' | b'-') {
            j += 1;
        }
        let base: u32 = if hex { 16 } else { 10 };
        if hex && at(j) == b'0' && (at(j + 1) | 0x20) == b'x' && at(j + 2).is_ascii_hexdigit() {
            j += 2;
        }
        let digits = j;
        let mut acc: u64 = 0;
        let mut overflow = false;
        while let Some(d) = (at(j) as char).to_digit(base) {
            match acc.checked_mul(u64::from(base)).and_then(|a| a.checked_add(u64::from(d))) {
                Some(a) => acc = a,
                None => overflow = true,
            }
            j += 1;
        }
        if j == digits {
            return (done(&out, false), out);
        }
        let v = if !hex {
            if neg {
                if overflow || acc > 1 << 63 { i64::MIN } else { (acc.cast_signed()).wrapping_neg() }
            } else if overflow || acc > i64::MAX as u64 {
                i64::MAX
            } else {
                acc.cast_signed()
            }
        } else if overflow {
            -1
        } else if neg {
            acc.wrapping_neg().cast_signed()
        } else {
            acc.cast_signed()
        };
        out.push(Scanned::Int(v));
        i = j;
    }
    (out.len().trunc::<i32>(), out)
}

fn int_at(v: &[Scanned], k: usize) -> u32 {
    match v.get(k) {
        Some(Scanned::Int(x)) => (*x).trunc::<u32>(),
        _ => 0,
    }
}

/// The flip/rotation byte of the callbacks: `(rot & 3) | ((flip != 0) << 7)`.
fn rotation_byte(rot: u32, flip: u32) -> u8 {
    ((rot & 3) as u8) | ((u8::from(flip != 0)) << 7)
}

/// The shared body of the texture and shadow callbacks: sscanf of the value with
/// " %lx , %lx , %lx , %lx , %d , %d , %d , %lx" (the last four start at 0) and, with 4 or more
/// conversions, (a, b, c, d, `rotation_byte(e`, f), g != 0, h).
fn scan_texture_remap(value: &str) -> Option<(u32, u32, u32, u32, u8, bool, u32)> {
    let (n, v) = scan(value, FMT_TEXTURE_REMAP);
    if n < 4 {
        return None;
    }
    let g = |k| int_at(&v, k);
    Some((g(0), g(1), g(2), g(3), rotation_byte(g(4), g(5)), g(6) != 0, g(7)))
}

/// Adds a texture mapping from the parsed value; the key is not used.
pub fn add_texture_remap_entry_callback(_key: &str, value: &str, mgr: &NetworkManager) {
    if let Some((a, b, c, d, r, chain, h)) = scan_texture_remap(value) {
        mgr.add_texture_mapping(a, b, c, d, r, chain, h);
    }
}

/// Same behaviour as the `AddShadowMapping` callback.
pub fn add_shadow_remap_entry_callback(_key: &str, value: &str, mgr: &NetworkManager) {
    if let Some((a, b, c, d, r, chain, h)) = scan_texture_remap(value) {
        mgr.add_shadow_mapping(a, b, c, d, r, chain, h);
    }
}

/// Parses the value with the format `" %64[^, ] , %lx , %lx , %lx , %d , %d"`, where the two ints default to 0.
/// With 4 or more fields parsed, looks up the name in the network type names case-insensitively. If found, inserts {type, b, c, `rotation_byte(d, e)`} under key `a` using `insert_multi`.
pub fn add_shadow_remap_by_edges_entry_callback(_key: &str, value: &str, mgr: &NetworkManager) {
    let (n, v) = scan(value, FMT_SHADOW_EDGE_REMAP);
    if n < 4 {
        return;
    }
    let Some(Scanned::Str(name)) = v.first() else { return };
    let Some(ty) = NETWORK_TYPE_NAMES.iter().position(|t| t.as_bytes().eq_ignore_ascii_case(name)) else {
        return;
    };
    let g = |k| int_at(&v, k);
    let e = ShadowRemapByEdgesEntry {
        network_type: ty.trunc::<u32>(),
        add: g(2),
        mask: g(3),
        rotation: rotation_byte(g(4), g(5)),
    };
    mgr.shadow_edge_remaps.borrow_mut().insert(g(1), e);
}

/// Parses the value with the format `" %lx , %lx , %lx , %lx"`.
/// With all 4 fields parsed, appends the four low words to the path remap list.
pub fn add_path_remap_entry_callback(_key: &str, value: &str, mgr: &NetworkManager) {
    let (n, v) = scan(value, FMT_PATH_REMAP);
    if n < 4 {
        return;
    }
    let g = |k| int_at(&v, k);
    mgr.path_remaps.borrow_mut().push(PathRemapEntry { value: g(0), mask: g(1), add: g(2), keep: g(3) });
}

/// Queries the occupant as a network occupant without a null check, then checks network flag 0x40000.
/// Then checks flag 4 on the occupant and posts message -1712385723 to it with data 0. Always returns true.
pub fn refresh_bridge_models_go(occ: &Rc<dyn OccupantInterface>) -> bool {
    let n = occ.as_network_occupant().expect("cRefreshBridgeModels::Go: QI null (the original crashes)");
    if n.has_network_flag(REFRESH_BRIDGE_NETWORK_FLAG) && occ.is_flag_set(4) {
        occ.post_occupant_message(REFRESH_BRIDGE_MESSAGE, 0);
    }
    true
}

/// Shuts the manager down and releases the 13 tools. The containers are freed by Rust's drop.
impl Drop for NetworkManager {
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

impl Object for NetworkManager {
    // Answers queries for `NetworkManagerInterface`, `Serializable`, interface 1, and `MessageTarget2Interface`.
    // The `Rc` clone handed out for each face serves as the reference count increment.
    framework::interfaces! { NetworkManager {
        dyn NetworkManagerInterface,
        dyn Serializable,
        dyn Object,
        dyn framework::message2::MessageTarget2Interface => |o| o.target(),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.add_ref_impl(),
            framework::refcount::Op::Release => self.release_impl(),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl framework::message2::MessageTarget2Interface for NetworkManager {
    /// Message-target entry point, reached through the `MessageTarget2Interface` subobject.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
}

/// The serializable face: the same Write/Read/GetCLSID as the main interface.
impl Serializable for NetworkManager {
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    framework::gzclsid! {
        return CLSID_NETWORK_MANAGER
    }
}

impl NetworkManagerInterface for NetworkManager {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the tool for the given network type as its `NetworkToolInterface` face.
    fn get_network_tool(&self, network_type: NetworkManager_eNetworkType, create_new: bool) -> Option<Rc<NetworkTool>> {
        self.network_tool(network_type, create_new)
    }
    fn destroy_network_occupants(&self, occupants: &[Rc<dyn OccupantInterface>]) {
        self.destroy_network_occupants_impl(occupants);
    }
    fn queue_removals(&self, immediate: bool) {
        self.queue_removals_impl(immediate);
    }
    /// The tool is the concrete `NetworkTool` and is dereferenced directly. It is reached through the tool's concrete face.
    /// Its only caller is the tool's occupant-destruction routine, which passes the tool itself.
    fn remove_or_replace_occupant(
        &self,
        tool: &NetworkTool,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        replaced: &mut bool,
    ) -> bool {
        let class = tool
            .self_tool()
            .and_then(|t| crate::network_tool::tool_class_of(&t))
            .expect("RemoveOrReplaceOccupant: the tool is a cSC4NetworkTool");
        self.remove_or_replace_occupant_impl(class.tool_base(), occupant, replaced)
    }
    /// Delegates to the subway occupant filter's check.
    fn is_occupant_subway_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        crate::subway_tool::SubwayOccupantFilter::is_occupant_subway_station(
            occupant.expect("IsOccupantSubwayStation(null): the original crashes"),
        )
    }
    /// Delegates to the pipe tool's occupant lookup.
    fn find_pipe_occupant(&self, x: i32, z: i32) -> Option<Rc<PipeOccupant>> {
        crate::pipe_tool::PipeTool::find_pipe_occupant(x, z)
    }
    /// Delegates to the pipe tool's connection occupant lookup.
    fn find_pipe_connection_occupant(&self, x: i32, z: i32) -> Option<Rc<PipeConnectionOccupant>> {
        crate::pipe_tool::PipeTool::find_pipe_connection_occupant(x, z)
    }
    fn get_all_intersection_pieces(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        occupant_manager: Option<&Rc<dyn OccupantManagerInterface>>,
        other_network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        self.get_all_intersection_pieces_impl(network_occupant, out_occupants, occupant_manager, other_network_occupant)
    }
    fn map_preview_texture(&self, piece_id: u32, out_rotation: &mut u8) -> u32 {
        self.map_preview_texture_impl(piece_id, out_rotation)
    }
    fn map_shadow_texture(&self, id: u32, out_rot_flip: &mut u8, flags: u32, raised: u32) -> u32 {
        self.map_shadow_texture_impl(id, out_rot_flip, flags, raised)
    }
    fn map_path(&self, value: u32) -> u32 {
        self.map_path_impl(value)
    }
    fn register_construction_crew(&self, crew: Option<&Rc<NetworkConstructionCrew>>) {
        self.register_construction_crew_impl(crew);
    }
    fn unregister_construction_crew(&self, crew: Option<&Rc<NetworkConstructionCrew>>) {
        self.unregister_construction_crew_impl(crew);
    }
    /// Returns a newly created water occupant filter.
    fn get_water_occupant_filter(&self) -> Rc<dyn OccupantFilterInterface> {
        crate::pipe_tool::WaterOccupantFilter::new()
    }
    /// Returns a newly created subway occupant filter.
    fn get_subway_occupant_filter(&self) -> Rc<dyn OccupantFilterInterface> {
        crate::subway_tool::SubwayOccupantFilter::new()
    }
    fn create_connection_node(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        network_type: NetworkManager_eNetworkType,
        point: &GridPoint<i32>,
        x: u32,
        y: u32,
        z: u32,
        flags: u8,
    ) -> bool {
        match self.create_connection_node_impl(network_type, point, x, y, z, flags) {
            Some(occ) => {
                *out_occupant = Some(occ);
                true
            }
            None => false,
        }
    }
    fn autoconnect_lot_nodes(&self, lot: Option<&Rc<dyn LotInterface>>, occupants: &[Rc<dyn OccupantInterface>]) {
        self.autoconnect_lot_nodes_impl(lot, occupants);
    }
    /// Looks up the English name for the network type in the shared name table. There is no bounds check on the index, so an out-of-range type panics here.
    fn get_english_network_name(&self, network_type: NetworkManager_eNetworkType) -> &'static str {
        NETWORK_TYPE_NAMES[network_type.0 as usize]
    }
    /// Takes a reference to the occupant and appends it to the retrofit list.
    /// A null occupant is not guarded and faults when the reference is taken.
    fn add_to_retrofit_list(&self, occupant: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let n = occupant.expect("AddToRetrofitList(null): the original crashes on AddRef");
        self.retrofit_list.borrow_mut().push(n.clone());
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_impl(istream)
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    /// Returns the class ID 0xc990bd46.
    fn get_gzclsid(&self) -> i32 {
        CLSID_NETWORK_MANAGER.cast_signed()
    }
    /// Same behaviour as the message-target entry point ([`NetworkManager::do_message_impl`]).
    /// This entry takes the legacy `Message2` message, read through [`LegacyMessage2`]. Only type and data fields 1..3 are available; data 4 and the unknown-interface field read as 0 and none.
    /// A null message is not guarded and faults on the type lookup.
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        let m = message.expect("DoMessage(null): the original crashes on GetType");
        self.do_message_impl(&LegacyMessage2(m.clone()))
    }
}

/// A legacy `framework::message::Message2` read as the Message2 of `DoMessage` (slot 29 of
/// NetworkManagerInterface): `GetType` and GetData1..3 pass through; the legacy message has no data 4,
/// string nor `Object` (0 / none). `DoMessage` only reads, so the setters are never called.
pub struct LegacyMessage2(pub Rc<dyn framework::message::Message2>);

impl framework::message2::Message2 for LegacyMessage2 {
    fn get_type(&self) -> u32 {
        self.0.get_type()
    }
    fn set_type(&self, _t: u32) {
        unreachable!("LegacyMessage2 is read-only (DoMessage does not write the message)")
    }
    fn get_has_data(&self, n: usize) -> bool {
        (1..=3).contains(&n)
    }
    fn get_data(&self, n: usize) -> u64 {
        match n {
            1 => self.0.get_data1(),
            2 => self.0.get_data2(),
            3 => self.0.get_data3(),
            _ => 0,
        }
    }
    fn set_data(&self, _n: usize, _v: u64) {
        unreachable!("LegacyMessage2 is read-only (DoMessage does not write the message)")
    }
    fn get_string(&self) -> Option<String> {
        None
    }
    fn set_string(&self, _s: Option<String>) {
        unreachable!("LegacyMessage2 is read-only (DoMessage does not write the message)")
    }
}

// ---------------------------------------------------------------------------------------------
// R-O3-01b: the interface lookup, Release, Init, DoMessage, the intersection pieces, the connection
// nodes, Read/Write.

/// Class ID of the network manager.
pub const CLSID_NETWORK_MANAGER: u32 = 0xc990bd46;
/// Querying this interface ID returns the manager itself (2843102348).
pub const IID_NETWORK_MANAGER: u32 = 0xa9764c8c;

/// Notifications subscribed on init, in this order: 0xa6b79602, 0x278e6003, 0xea3b0af1, and so on.
/// 651370178 is subscribed before 651370177, the reverse of the order used at shutdown.
pub const INIT_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::ViewChanged,
    msg::TerrainEditA,
    msg::LongTerrainOperationBegin,
    msg::SeaportRebuildWaterMap,
    msg::WaterSurfaceDisplay,
    msg::CityPreShutdown,
    msg::CityPostInit,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::NightEnded,
    msg::NightStarted,
];

/// Cell offsets of the neighbour across edges 0..3; the X offsets are listed here and the matching Z offsets in the companion table.
pub const K_NEXT_X: [i32; 4] = [-1, 0, 1, 0];
pub const K_NEXT_Z: [i32; 4] = [0, -1, 0, 1];

/// The intersection-piece network flag (`HasNetworkFlag(0x10_0000)` in `GetAllIntersectionPieces2`,
/// `GetNetworkFlag & 0x10_0000` in `RemoveOrReplaceOccupant`).
pub const INTERSECTION_PIECE_FLAG: u32 = 0x10_0000;
/// NetworkORFilter(8015) of GetAllIntersectionPieces/AutoconnectLotNodes (the road-like
/// types) and `AutoconnectLotNodes`' NetworkORFilter(176).
pub const ROAD_LIKE_NETWORK_FLAGS: u32 = 8015;
pub const OTHER_NETWORK_FLAGS: u32 = 176;
/// Tolerance for the terrain height check in `DoMessage`. The corner check adds a cell size of 16.0 to the coordinates.
pub const TERRAIN_HEIGHT_TOLERANCE: f64 = 0.01;
pub const TERRAIN_CELL_SIZE: f32 = 16.0;
/// The empty dirty rectangle: minimum corner at `i32::MAX`, maximum corner at -1, so it contains no cells.
pub const EMPTY_DIRTY_RECT: [i32; 4] = [i32::MAX, i32::MAX, -1, -1];
/// The `ORFilter` masks of the `DoMessage` occupant scans (`movl $0x1fff, 0x14` and `$0x90`).
pub const TERRAIN_CHECK_NETWORK_FLAGS: u32 = 8191;
pub const UNDERGROUND_NETWORK_FLAGS: u32 = 144;

impl NetworkManager {
    /// Interface IDs that interface lookup accepts: Serializable (an embedded subobject), MessageTarget2Interface, 1, and NetworkManagerInterface (this object).
    pub fn qi_accepts(iid: u32) -> bool {
        matches!(iid, IID_IGZ_SERIALIZABLE | framework::message2::IID_IGZMESSAGETARGET2 | 1 | IID_NETWORK_MANAGER)
    }

    /// Releases one reference. When the count is below 2 the object is destroyed and 0 is returned without changing the count; otherwise the count is decremented and returned.
    /// The memory belongs to the Rc here, so destruction is the last Rc's drop.
    pub fn release_impl(&self) -> u32 {
        let n = self.ref_count.get();
        if n < 2 {
            return 0;
        }
        self.ref_count.set(n - 1);
        n - 1
    }

    /// Runs only once. Stores the negation of the language's road-driving-side setting, which is read without a null check.
    /// If the MS2 service is present, registers the 11 notifications, clears the state flag, and creates the 13 network tools by type (pipe, power line and subway tools are specialised). Each new tool takes a reference into the tool table, and any previous tool is released.
    /// Without MS2 no tools are created. Returns true.
    pub fn init_impl(&self) -> bool {
        if self.inited_get() {
            return true;
        }
        self.inited_set(true);
        let lu = av_win::controls::value_support::language_utility()
            .expect("GetLanguageUtility(0) null: the original crashes");
        self.path_remap_enabled_set(!lu.get_language_road_driving_side());
        let Some(ms2) = sl_ms2() else { return true };
        if let Some(t) = self.target() {
            INIT_NOTIFICATIONS.add(&*ms2, &t);
        }
        self.dirty_rect_pending_set(false);
        for ty in 0..13u32 {
            let tool = new_network_tool(NetworkManager_eNetworkType(ty));
            let old = self.tools.borrow_mut()[ty as usize].replace(tool);
            drop(old);
        }
        true
    }

    /// Handles a message by its type; every case returns true.
    /// Shutdown: shuts down the first crew in the list repeatedly until none remain, then releases and clears the 13 tools.
    /// Retrofit: if it is night on the 24-hour clock, turns the lights on.
    /// Sets the state flag to 1 and empties the dirty rectangle.
    /// Refreshes bridge models for all occupants.
    /// Terrain modified: calls `do_terrain_modified`; then, if the state flag is clear, also calls `update_underground_heights`.
    /// Underground heights update: calls `update_underground_heights`.
    /// Lit/unlit: sets every lightable occupant to lit or unlit as requested.
    /// View change: if the stored value of the old or new view changes, runs the view-rotation-change handler.
    /// Occupant add/remove: the globally managed occupant from the first view is appended to, or removed from, the occupant list. Removal moves the last entry into the freed slot.
    pub fn do_message_impl(&self, msg: &dyn framework::message2::Message2) -> bool {
        msg::match_msg!(msg {
            msg::CityPreShutdown(_) => {
                self.shutdown_crews();
                let tools: Vec<_> = self.tools.borrow_mut().iter_mut().map(Option::take).collect();
                drop(tools);
            }
            msg::CityPostInit(_) => {
                self.retrofit();
                let clock = ::av_effects::scrubber_effect::sp_24_hour_clock()
                    .expect("SL::sp24HourClock null: the original crashes");
                if clock.is_night() {
                    self.set_lights(true);
                }
            }
            msg::LongTerrainOperationBegin(_) => {
                self.dirty_rect_pending_set(true);
                self.dirty_rect_set(EMPTY_DIRTY_RECT);
            }
            msg::WaterSurfaceDisplay(_) => {
                let om = ctx().occupant_manager();
                om.iterate_occupants(
                    refresh_bridge_models_cb,
                    std::ptr::null_mut(),
                    None,
                    None,
                    DO_VIEW_ROTATION_OCCUPANT_TYPE,
                );
            }
            msg::TerrainEditA(_) => {
                self.do_terrain_modified(msg);
                if !self.dirty_rect_pending_get() {
                    self.update_underground_heights();
                }
            }
            msg::SeaportRebuildWaterMap(_) => self.update_underground_heights(),
            msg::NightEnded(_) => self.set_lights(false),
            msg::NightStarted(_) => self.set_lights(true),
            msg::ViewChanged(_) => {
                let (from, to) = (view_rotation_of(msg.get_data(1)), view_rotation_of(msg.get_data(2)));
                if from != to {
                    self.do_view_rotation_change(from, to);
                }
            }
            msg::OccupantRemoved(_) => {
                let Some(n) = message_network_occupant(msg) else { return true };
                if n.is_managed_globally() {
                    let removed = {
                        let mut v = self.network_occupants.borrow_mut();
                        v.iter().position(|e| same_object(e, &n)).map(|i| v.swap_remove(i))
                    };
                    drop(removed);
                }
            }
            msg::OccupantInserted(_) => {
                let Some(n) = message_network_occupant(msg) else { return true };
                if n.is_managed_globally() {
                    self.network_occupants.borrow_mut().push(n);
                }
            }
            _ => {}
        });
        true
    }

    /// `DoMessage` 651370178: `while (crews != end) crews.front()->Shutdown()`
    /// (Shutdown unregisters the crew; one that does not leaves the original looping too).
    fn shutdown_crews(&self) {
        loop {
            let first = self.crews.borrow().first().cloned();
            let Some(c) = first else { break };
            // Shutdown, which unregisters the crew from `crews`.
            c.shutdown();
        }
    }

    /// `DoMessage` -908421400/-908421399 (and 651370177 at night): for each of `network_occupants`,
    /// in order, `CanBeLit` then `SetLit`.
    fn set_lights(&self, lit: bool) {
        let occupants = self.network_occupants.borrow().clone();
        for n in &occupants {
            if n.can_be_lit() {
                n.set_lit(lit);
            }
        }
    }

    /// `DoMessage` 663642115, the terrain-modified part. The cell rect of the message: x from
    /// (`GetData1` >> 16) - 1 to (u16)GetData1, z from (`GetData2` >> 16) - 1 to (u16)GetData2, the
    /// minimum kept at 0 only when the high half is 0 and the maximum clamped to `CellCount` - 1
    /// (signed compares). It becomes the dirty rect `dirty_rect` (`dirty_rect_pending` cleared) or
    /// widens it. Unless `GetData4` is 5, the network occupants of the rect
    /// (`GetOccupantsByStandardCityCells`, `ORFilter` 0x1fff) are checked; those that fail go to a
    /// list passed to the manager's destroy step and the occupant manager's release-list call (the
    /// others are Released): `GetData4` 4 keeps everything; 3 checks every occupant; other values
    /// skip pipes (`IsOfType` 4) and subways (7). A check compares the occupant's `GetAltitude`
    /// with the terrain's at the 4 corners of its cell (x = cell << 4, corner
    /// + 16.0f); `d < 0` or `(double)d > 0.01` fails, and with `GetData4` 6 an occupant with
    ///   network flag 0x80000 survives anyway.
    pub fn do_terrain_modified(&self, msg: &dyn framework::message2::Message2) {
        let d1 = msg.get_data(1).trunc::<u32>();
        let d2 = msg.get_data(2).trunc::<u32>();
        let (hx, hz) = (d1 >> 16, d2 >> 16);
        let mut x0 = hx.cast_signed() - 1;
        let mut z0 = hz.cast_signed() - 1;
        let mut x1 = (d1 & 0xffff).cast_signed();
        let mut z1 = (d2 & 0xffff).cast_signed();
        let city = ctx().city();
        let (cells_x, cells_z) = (city.cell_count_x(), city.cell_count_z());
        if hx == 0 {
            x0 = 0;
        }
        if hz == 0 {
            z0 = 0;
        }
        if x1 >= cells_x {
            x1 = cells_x - 1;
        }
        if z1 >= cells_z {
            z1 = cells_z - 1;
        }
        let mut r = self.dirty_rect_get();
        if !self.dirty_rect_pending_get() {
            r = [x0, z0, x1, z1];
        } else {
            if x0 < r[0] {
                r[0] = x0;
            }
            if x1 > r[2] {
                r[2] = x1;
            }
            if z0 < r[1] {
                r[1] = z0;
            }
            if z1 > r[3] {
                r[3] = z1;
            }
        }
        self.dirty_rect_set(r);
        if msg.get_data(4).trunc::<u32>() == 5 {
            return;
        }
        let om = ctx().occupant_manager();
        let mut found: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let mut doomed: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let filter: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(TERRAIN_CHECK_NETWORK_FLAGS);
        if om.get_occupants_by_standard_city_cells_filter(
            &mut found,
            Some(&[x0, z0]),
            Some(&[x1, z1]),
            Some(&filter),
            u32::MAX,
        ) {
            for occ in &found {
                let n = network_occupant_of(&**occ);
                if msg.get_data(4).trunc::<u32>() == 4 {
                    continue;
                }
                let check = msg.get_data(4).trunc::<u32>() == 3
                    || (!n.is_of_type(NetworkManager_eNetworkType(4)) && !n.is_of_type(NetworkManager_eNetworkType(7)));
                if !check {
                    continue;
                }
                let (mut cx, mut cz) = (0u32, 0u32);
                n.get_occupied_cell(&mut cx, &mut cz);
                if !network_off_terrain(&*n, cx, cz) {
                    continue;
                }
                if msg.get_data(4).trunc::<u32>() == 6 && n.has_network_flag(0x80000) {
                    continue;
                }
                doomed.push(occ.clone());
            }
        }
        self.destroy_network_occupants_impl(&doomed);
        ctx().occupant_manager().release_occupant_list(&mut doomed);
        drop(filter);
        found.clear();
        drop(om);
    }

    /// `DoMessage` 1782254333 (and 663642115 with `dirty_rect_pending` clear): with a non-empty
    /// dirty rect, the pipes and subways of the rect (`ORFilter` 0x90) have their cells gathered
    /// per type (`IsOfType` 0..12, `GetOccupiedCell`), and for the pipes (4) then the subways (7),
    /// when there are some, the tool for the type runs Init, the underground-height update for the
    /// cells of the type, and Shutdown; the rect is emptied. `dirty_rect_pending` = 0 in every
    /// case.
    pub fn update_underground_heights(&self) {
        let r = self.dirty_rect_get();
        if r[0] <= r[2] && r[1] <= r[3] {
            let mut cells: Vec<Vec<GridPoint<u32>>> = vec![Vec::new(); 13];
            let om = ctx().try_occupant_manager();
            let mut found: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            let filter: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(UNDERGROUND_NETWORK_FLAGS);
            let om_ref = om.as_ref().expect("SL::spOccupantManager null: the original crashes");
            if om_ref.get_occupants_by_standard_city_cells_filter(
                &mut found,
                Some(&[r[0], r[1]]),
                Some(&[r[2], r[3]]),
                Some(&filter),
                u32::MAX,
            ) {
                let mut pipes: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
                let mut subways: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
                for occ in &found {
                    let n = network_occupant_of(&**occ);
                    for t in 0..13u32 {
                        if !n.is_of_type(NetworkManager_eNetworkType(t)) {
                            continue;
                        }
                        let (mut px, mut pz) = (0u32, 0u32);
                        n.get_occupied_cell(&mut px, &mut pz);
                        cells[t as usize].push(GridPoint { x: px, y: pz });
                        if t == 4 {
                            pipes.push(n.clone());
                        } else if t == 7 {
                            subways.push(n.clone());
                        }
                    }
                }
                for (ty, list) in [(4u32, &mut pipes), (7u32, &mut subways)] {
                    if list.is_empty() {
                        continue;
                    }
                    let nm = ::av_lib::sl_accessor::network_manager()
                        .expect("SL::NetworkManager() null: the original crashes");
                    let Some(tool) = stored_tool(&*nm, ty) else { continue };
                    tool.init();
                    update_underground_occupant_terrain_heights(&tool, cells[ty as usize].clone(), list, ty);
                    tool.shutdown();
                }
                // Unlike the original game, the two lists' references are never released by hand;
                // the Rcs drop.
            }
            drop(filter);
            found.clear();
            drop(om);
            self.dirty_rect_set(EMPTY_DIRTY_RECT);
        }
        self.dirty_rect_pending_set(false);
    }

    /// Only a network occupant with the flag bit set is considered. Otherwise (no network flag `0x10_0000`) returns the result of removing the occupant from the occupant manager.
    /// For an intersection piece, first looks up the tool's cell info at the occupant's position. If removal succeeds, sets a state field to 1, re-inserts the cell's occupant with zero offsets and no extra data, and sets `replaced` to true. Returns true.
    /// In this port the cell info is a closure, so the cell is looked up again when inserting (a cache hit). The tool's insertion hook is private to the network tool module.
    pub fn remove_or_replace_occupant_impl(
        &self,
        tool: &crate::network_tool::NetworkTool,
        occ: Option<&Rc<dyn OccupantInterface>>,
        replaced: &mut bool,
    ) -> bool {
        let Some(occ) = occ else { return false };
        if occ.get_flags() & 1 == 0 {
            return false;
        }
        let Some(n) = occ.as_network_occupant() else {
            return false;
        };
        let om = || ctx().occupant_manager();
        if n.get_network_flag() & INTERSECTION_PIECE_FLAG == 0 {
            return om().remove_occupant(Some(occ), false, 0);
        }
        let (mut x, mut z) = (0u32, 0u32);
        n.get_occupied_cell(&mut x, &mut z);
        let id = x.wrapping_add(z << 16);
        tool.get_cell_info(id, |_| ());
        if !om().remove_occupant(Some(occ), false, 0) {
            return false;
        }
        let solved = SolvedCell { id: 0, rotation: 0, cell: 0 };
        tool.store_building(1);
        tool.get_cell_info(id, |cell| tool.insert_network_occupant(cell, &solved, None))
            .expect("GetCellInfo null: the original passes it to InsertNetworkOccupant");
        *replaced = true;
        true
    }

    /// Takes a reference to the piece and adds it to the list, then adds its `AsOccupant` view.
    /// For each of the four cells across its edges within grid bounds, finds the first occupant passing the filter that is a network occupant with flag `0x10_0000` and is not already listed. If it is part of the same structure as the root, recurses on it.
    /// Returns true.
    // `self` only forwards the recursion; the method is part of the public surface.
    #[allow(clippy::self_only_used_in_recursion)]
    pub fn get_all_intersection_pieces2(
        &self,
        piece: &dyn NetworkOccupantInterface,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
        om: Option<&Rc<dyn OccupantManagerInterface>>,
        root: &Rc<dyn NetworkOccupantInterface>,
        filter: &Rc<dyn OccupantFilterInterface>,
    ) -> bool {
        list.push(piece.as_occupant().expect("AsOccupant null: the original pushes it"));
        let (mut x, mut z) = (0u32, 0u32);
        piece.get_occupied_cell(&mut x, &mut z);
        for i in 0..4 {
            let cx = x.wrapping_add(K_NEXT_X[i].cast_unsigned());
            let cz = z.wrapping_add(K_NEXT_Z[i].cast_unsigned());
            let city = ctx().city();
            if cx >= city.cell_count_x().cast_unsigned() || cz >= city.cell_count_z().cast_unsigned() {
                continue;
            }
            let om = om.expect("GetAllIntersectionPieces2: null occupant manager (the original crashes)");
            let mut found: Option<Rc<dyn OccupantInterface>> = None;
            if !om.get_first_occupant_by_standard_city_cell_filter(
                &mut found,
                cx.cast_signed(),
                cz.cast_signed(),
                Some(filter),
            ) {
                continue;
            }
            let o = found.expect("GetFirstOccupantByStandardCityCell true with null: the original crashes on QI");
            let Some(m) = o.as_network_occupant() else { continue };
            if !m.has_network_flag(INTERSECTION_PIECE_FLAG) {
                continue;
            }
            let mo = m.as_occupant();
            if list.iter().any(|e| mo.as_ref().is_some_and(|mo| same_object(e, mo))) {
                continue;
            }
            if m.is_part_of_the_same_structure(Some(root)) {
                self.get_all_intersection_pieces2(&*m, list, Some(om), root, filter);
            }
        }
        true
    }

    /// Defaults the occupant manager to the global one and the root to the piece. Unless the piece is already in the list, collects intersection pieces with a network filter for type 8015.
    /// Returns true.
    pub fn get_all_intersection_pieces_impl(
        &self,
        piece: Option<&Rc<dyn NetworkOccupantInterface>>,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
        om: Option<&Rc<dyn OccupantManagerInterface>>,
        root: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        let om = om.cloned().or_else(|| av_iface::prelude::ctx().try_occupant_manager());
        let filter: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(ROAD_LIKE_NETWORK_FLAGS);
        let piece = piece.expect("GetAllIntersectionPieces(null): the original crashes on AsOccupant");
        let me = piece.as_occupant();
        let listed = list.iter().any(|e| me.as_ref().is_some_and(|me| same_object(e, me)));
        if !listed {
            self.get_all_intersection_pieces2(&**piece, list, om.as_ref(), root.unwrap_or(piece), &filter);
        }
        true
    }

    /// Runs the stored tool for this type (no null check): initialises it, places a network occupant at (x, z) with ID 256, not forced, of this type, then shuts it down.
    /// The cell's first network occupant matching the type's flag becomes the node. On a lot with a building, the four vertex heights come from the tool's network-height conversion applied to the building's y position.
    /// If `path_override` is nonzero, sets the connection path ID override and the quad draw (piece ID and `quad`).
    /// Sets network flags 0x200000 and 0x8000000, clears 0x2000000 and 0x4000000, makes the node unusable, and sets its connection edge types from `edges_a` and `edges_b`.
    /// Stores the node in `out` with a new reference and returns true; otherwise returns false.
    #[allow(clippy::too_many_arguments)]
    pub fn create_connection_node_impl(
        &self,
        ty: NetworkManager_eNetworkType,
        pt: &GridPoint<i32>,
        edges_a: u32,
        edges_b: u32,
        path_override: u32,
        quad: u8,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let tool = self.network_tool(ty, false)?;
        tool.init();
        tool.place_network_occupant_by_id(pt.x, pt.y, 256, false, ty);
        tool.shutdown();
        let filter: Rc<dyn OccupantFilterInterface> =
            NetworkORFilter::with_flags(K_FLAG_FOR_NETWORK_TYPE[ty.0 as usize]);
        let om = ctx().occupant_manager();
        let mut found: Option<Rc<dyn OccupantInterface>> = None;
        if !om.get_first_occupant_by_standard_city_cell_filter(&mut found, pt.x, pt.y, Some(&filter)) {
            return None;
        }
        let occ = found?;
        let n = occ.as_network_occupant()?;
        let lm = ctx().lot_manager();
        if let Some(lot) = lm.get_lot(pt.x, pt.y, false)
            && let Some(b) = lot.get_building()
            && let Some(t) = self.network_tool(ty, false)
        {
            let mut pos = [0f32; 3];
            b.as_occupant().get_position(&mut pos);
            let h = network_height_for_terrain_height(&t, pos[1]);
            n.set_vertex_heights(&[h, h, h, h]);
        }
        if path_override != 0 {
            n.set_connection_path_id_override(path_override);
            n.set_quad_draw(n.piece_id().cast_unsigned(), quad);
        }
        n.set_network_flag(0x200000);
        n.set_network_flag(0x8000000);
        n.clear_network_flag(0x2000000);
        n.clear_network_flag(0x4000000);
        n.set_usable(false);
        n.set_connection_node_edge_types(edges_a, edges_b);
        Some(occ)
    }

    /// For each node, its type is the first of the 13 network types whose flag it has (13 if none). The occupant filter is 8015 when bit `type` of 8015 is set, otherwise 176.
    /// Open edges are the connection edge types with a type in bits 0..2, minus the active edges. The edge-type bytes are packed into bits with a multiply and shift.
    /// For each open edge, when it is edge 0 or 1, or its neighbour cell lies outside the lot's bounding rect, and that cell has an occupant passing the filter: while the cell is inside the rect, the walk extends one cell further as long as the next cell has an occupant.
    /// Then takes a reference to the stored tool for the type (no null check), initialises it, places occupants from the node cell to the end cell, shuts it down, and releases it.
    pub fn autoconnect_lot_nodes_impl(&self, lot: Option<&Rc<dyn LotInterface>>, nodes: &[Rc<dyn OccupantInterface>]) {
        let road: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(ROAD_LIKE_NETWORK_FLAGS);
        let other: Rc<dyn OccupantFilterInterface> = NetworkORFilter::with_flags(OTHER_NETWORK_FLAGS);
        let om = ctx().try_occupant_manager();
        let lot = lot.expect("AutoconnectLotNodes(null lot): the original crashes");
        let mut rect = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut rect);
        for node in nodes {
            let n = node
                .as_network_occupant()
                .expect("AutoconnectLotNodes: QI null, the original crashes on HasNetworkFlag");
            let ty = K_FLAG_FOR_NETWORK_TYPE.iter().position(|f| n.has_network_flag(*f)).unwrap_or(13).trunc::<u32>();
            if ty >= 13 {
                continue;
            }
            let filter = if (ROAD_LIKE_NETWORK_FLAGS >> ty) & 1 == 0 { &other } else { &road };
            let (mut ncx, mut ncz) = (0u32, 0u32);
            n.get_occupied_cell(&mut ncx, &mut ncz);
            let (mut first, mut edge_types) = (0u32, 0u32);
            n.get_connection_node_edge_types(&mut first, &mut edge_types);
            let active = n.get_active_edges().trunc::<u8>();
            let open = (((edge_types & 0x0707_0707).wrapping_add(0x0707_0707) & 0x0808_0808).wrapping_mul(0x0102_0408)
                >> 27)
                & !(u32::from(active));
            let (cx, cz) = (ncx.cast_signed(), ncz.cast_signed());
            for e in 0..4usize {
                if (open >> e) & 1 == 0 {
                    continue;
                }
                let (dx, dz) = (K_NEXT_X[e], K_NEXT_Z[e]);
                let (mut bx, mut bz) = (cx, cz);
                let mut x = dx.wrapping_add(bx);
                let mut z = dz.wrapping_add(bz);
                if !(e < 2 || rect.x1 > x || rect.y1 > z || rect.x2 < x || rect.y2 < z) {
                    continue;
                }
                let om = om.as_ref().expect("SL::spOccupantManager null: the original crashes");
                let mut found: Option<Rc<dyn OccupantInterface>> = None;
                if om.get_first_occupant_by_standard_city_cell_filter(&mut found, x, z, Some(filter)) {
                    if rect.x1 <= x {
                        loop {
                            let zz = dz.wrapping_add(bz);
                            if rect.y1 > zz {
                                break;
                            }
                            let xx = dx.wrapping_add(bx);
                            if rect.x2 < xx || rect.y2 < zz {
                                break;
                            }
                            found = None;
                            let nx = (dx << 1).wrapping_add(bx);
                            let nz = (dz << 1).wrapping_add(bz);
                            if !om.get_first_occupant_by_standard_city_cell_filter(&mut found, nx, nz, Some(filter)) {
                                z = zz;
                                x = xx;
                                break;
                            }
                            x = x.wrapping_add(dx);
                            z = z.wrapping_add(dz);
                            bz = bz.wrapping_add(dz);
                            bx = bx.wrapping_add(dx);
                            if rect.x1 > dx.wrapping_add(bx) {
                                break;
                            }
                        }
                    }
                    let tool = self.network_tool(NetworkManager_eNetworkType(ty), false);
                    let Some(tool) = tool else { continue };
                    tool.init();
                    tool.place_network_occupants(ncx.cast_signed(), ncz.cast_signed(), x, z, 0, None, true, -1);
                    tool.shutdown();
                }
                drop(found);
            }
        }
        drop(other);
        drop(road);
    }

    /// Fails on a stream error or a version other than 1. Reads a count, then that many network occupants, appending each to the occupant list. Any failure returns false.
    /// Returns true if the stream reports no error.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        if s.get_error() {
            return false;
        }
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut count = 0u32;
        s.get_uint32(&mut count);
        let u = s;
        for _ in 0..count {
            let Ok(occ) = ::av_lib::load_save::read_serializable::<dyn NetworkOccupantInterface>(u, false) else {
                return false;
            };
            let Some(occ) = occ else {
                return false;
            };
            self.network_occupants.borrow_mut().push(occ);
        }
        !s.get_error()
    }

    /// Writes version 1, the occupant count, then each occupant. Returns whether the stream has no error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let occupants = self.network_occupants.borrow().clone();
        s.set_uint32(occupants.len().trunc::<u32>());
        let u = s;
        for n in &occupants {
            ::av_lib::load_save::write_serializable_rc(u, Some(n));
        }
        !s.get_error()
    }
}

/// Called for each occupant during the bridge model refresh. The data argument is null and unused.
fn refresh_bridge_models_cb(occ: &Rc<dyn OccupantInterface>, _data: *mut c_void) -> bool {
    refresh_bridge_models_go(occ)
}

/// Same COM object (the original compares the pointers).
fn same_object<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The `static_cast` of an occupant the network filter let through to its NetworkOccupant
/// (`occ - 8`); here the QI 0xa821ef94 (a non-network occupant would be undefined in the original).
fn network_occupant_of(occ: &dyn OccupantInterface) -> Rc<dyn NetworkOccupantInterface> {
    occ.as_network_occupant().expect("the ORFilter only lets network occupants through")
}

/// Checks whether a network occupant's altitude differs from the terrain height at its cell. Samples the four corners of the cell, offset by 16 units, with cell coordinates scaled by 16 (`cell_x << 4`).
/// Returns true at the first corner where the difference is below 0, or, compared as a double, above 0.01. NaN differences never trigger it.
pub fn network_off_terrain(n: &dyn NetworkOccupantInterface, cell_x: u32, cell_z: u32) -> bool {
    let terrain = ctx().terrain();
    let x = ((cell_x.cast_signed()) << 4).to_f32_lossy();
    let z = ((cell_z.cast_signed()) << 4).to_f32_lossy();
    let bad = |d: f32| d < 0.0 || f64::from(d) > TERRAIN_HEIGHT_TOLERANCE;
    if bad(n.get_altitude(x, z) - terrain.get_altitude(x, z)) {
        return true;
    }
    let x16 = x + TERRAIN_CELL_SIZE;
    if bad(n.get_altitude(x16, z) - terrain.get_altitude(x16, z)) {
        return true;
    }
    let z16 = z + TERRAIN_CELL_SIZE;
    if bad(n.get_altitude(x, z16) - terrain.get_altitude(x, z16)) {
        return true;
    }
    bad(n.get_altitude(x16, z16) - terrain.get_altitude(x16, z16))
}

/// The `GetVoid1` occupant of the occupant messages, QI'd to NetworkOccupantInterface (0xa821ef94); the
/// message keeps it as `Object` (convention of the other `DoMessage` ports).
fn message_network_occupant(msg: &dyn framework::message2::Message2) -> Option<Rc<dyn NetworkOccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(msg)?.as_network_occupant()
}

/// The int in the view that a view-rotation message points at (read without a null test).
/// The message carries the address in its data slot, as a raw pointer.
fn view_rotation_of(p: u64) -> i32 {
    let p = p.wrap::<usize>() as *const u8;
    assert!(!p.is_null(), "view-rotation message without a view: the original crashes");
    // SAFETY: the sender stores the address of a live view struct (at least 8 bytes), as the original does.
    let q = unsafe { p.add(4) };
    // SAFETY: `q` is inside that struct; read_unaligned has no alignment requirement.
    unsafe { std::ptr::read_unaligned(q.cast::<i32>()) }
}

/// The stored network tool of the type as the tool interface; None while its slot is empty.
fn stored_tool(nm: &dyn NetworkManagerInterface, ty: u32) -> Option<Rc<dyn NetworkToolInterface>> {
    nm.get_network_tool(NetworkManager_eNetworkType(ty), false)
}

/// Passes the pipe or subway tool (reached through interface 1, with its reference released) and the occupants, as underground occupants, to the tool's terrain-height update.
/// The update empties the list it receives, so the caller's list is emptied too. The list holds the same pointers.
fn update_underground_occupant_terrain_heights(
    tool: &Rc<dyn NetworkToolInterface>,
    cells: Vec<GridPoint<u32>>,
    occupants: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
    ty: u32,
) {
    use crate::underground_network_tool::UndergroundToolOccupant;
    let class = crate::network_tool::tool_class_of(tool)
        .expect("the pipe and subway tools are underground network tools of this crate");
    let (under, virtuals) = class.underground().unwrap_or_else(|| {
        panic!("DoMessage: the tool of type {ty} is no cSC4UndergroundNetworkTool (the original casts blindly)")
    });
    let mut list: Vec<Rc<dyn UndergroundToolOccupant>> = occupants
        .iter()
        .map(|o| {
            let u = o.as_underground_occupant().expect("a pipe/subway occupant is a cSC4UndergroundOccupant");
            virtuals.tool_occupant_of(&u).expect("cSC4UndergroundOccupant as the tool sees it")
        })
        .collect();
    under.update_underground_occupant_terrain_heights(virtuals, cells, &mut list, ty);
    occupants.clear();
}

/// Converts a terrain height to the network height for this tool. Pipe and subway tools override this conversion; other tools use the default, which returns the height unchanged.
fn network_height_for_terrain_height(tool: &Rc<dyn NetworkToolInterface>, h: f32) -> f32 {
    let class = crate::network_tool::tool_class_of(tool).expect("a network tool of this crate");
    let base = class.tool_base();
    base.hooks().get_network_height_for_terrain_height(base, h)
}

#[cfg(test)]
mod tests_faces;

#[cfg(test)]
mod tests_corrupt_input {
    use super::*;

    /// Behaviour: a saved network list whose entry is a null serializable is rejected as a failed load instead of
    /// panicking, and a truncated list is rejected too.
    #[test]
    fn read_rejects_null_and_truncated_entries() {
        let seg = av_testkit::ram::RamSegment::new();
        let mut null_entry = 1u16.to_le_bytes().to_vec();
        null_entry.extend_from_slice(&1u32.to_le_bytes());
        null_entry.extend_from_slice(&0u32.to_le_bytes());
        seg.set_record(1, 2, 3, null_entry);
        let m = NetworkManager::blank();
        assert!(!seg.read(&*m, 1, 2, 3));
        assert!(m.network_occupants.borrow().is_empty());
        let mut truncated = 1u16.to_le_bytes().to_vec();
        truncated.extend_from_slice(&5u32.to_le_bytes());
        seg.set_record(1, 2, 3, truncated);
        assert!(!seg.read(&*m, 1, 2, 3));
    }

    /// Behaviour: with no tool stored (before `init`, or after shutdown) creating a connection node answers None
    /// instead of panicking.
    #[test]
    fn create_connection_node_without_a_tool_is_none() {
        let m = NetworkManager::blank();
        let pt = GridPoint { x: 1, y: 1 };
        assert!(m.create_connection_node_impl(NetworkManager_eNetworkType(0), &pt, 0, 0, 0, 0).is_none());
        assert!(m.create_connection_node_impl(NetworkManager_eNetworkType(13), &pt, 0, 0, 0, 0).is_none());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<NetworkManagerState>();
    }

    #[test]
    fn blank_manager_has_the_empty_dirty_rect_and_cleared_flags() {
        let m = NetworkManager::blank();
        assert_eq!(m.dirty_rect_get(), [i32::MAX, i32::MAX, -1, -1]);
        assert!(!m.inited_get() && !m.path_remap_enabled_get() && !m.dirty_rect_pending_get());
        assert!(!m.queue_removals_on_get());
    }
}
