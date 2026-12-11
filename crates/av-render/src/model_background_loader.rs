//! Loads in the background the models of the occupants around the view, as tasks in a list guarded by a critical section.
//! The timers are `Timer` from `sc424_hour_clock.rs`. The resource manager is an `PersistResourceManagerInterface`: `GetResource` goes through av_res's slots and the rest of the body is in `load_resources_with`. The shared resource manager is reached through `av_res::exemplar_cache::sp_rm_slots`. There is no system-memory query of its own: `ExpandLoadRect` uses `model_maker.rs`'s `system_memory`, and its body is in `expand_load_rect_with`.

use av_api::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::types::ResponseCurve;
use av_iface::*;
use framework::libcxx::{ByAddress, LibcxxHash, UnorderedSet};
use framework::threading::CriticalSection;

/// Interface ID passed to `GetResource` to fetch model resources: `0x456b8f1d`.
pub const IID_MODEL_RESOURCE: u32 = 0x456b_8f1d;
/// Type/group of the tunables exemplar (`0x7a4a8458_6534284a`) and its base instance (`0x0b579c20`).
pub const TUNABLES_TYPE: u32 = 0x6534_284a;
pub const TUNABLES_GROUP: u32 = 0x7a4a_8458;
pub const TUNABLES_INSTANCE: u32 = 0x0b57_9c20;
/// cISCResExemplar IID of the `GetResource` for the tunables (0xa52160f5).
pub const IID_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// This exists only in Avenue (B0444): the most one live animation tick of the loader may spend outside a zoom's staging, in the timer's µs: [`PORT_THREAD_WINDOW_US`] of prefetch plus [`PORT_PROCESS_WINDOW_US`] of model building, each checked after every cell.
/// Each animation tick runs the prefetch and then the model building, both on the main thread. The retail tunables give the prefetch 15000 µs per call for the rings inside the view, and the model building 3000000 µs, so the models of every cell the prefetch gathered would be built in the same tick. Measured on a 120 Hz Retina display, a tick that long, or an earlier 100 ms visible pass, turned 3.6 ms pan frames into 33-47 ms ones and zooms into 206-321 ms freezes.
/// Unlike the original game, a tick gets at most this budget (plus the one cell it is on), so the loader never takes a 120 Hz frame (8.33 ms) by itself; the rest waits for the next tick. The windows only lower the retail curves (the far rings keep 1000 µs). The tests and the deterministic mode keep the retail windows (see [`ModelBackgroundLoader::init`]).
pub const PORT_PAN_FRAME_BUDGET_US: u32 = 2_500;

/// This exists only in Avenue (B0444): the most the prefetch call may run in the game, in the timer's µs, checked after every cell (see
/// [`PORT_PAN_FRAME_BUDGET_US`]).
pub const PORT_THREAD_WINDOW_US: u32 = 1_000;

/// This exists only in Avenue (B0444): the most the model-building call may run in the game, in the timer's µs, after at least one cell (see
/// [`PORT_PAN_FRAME_BUDGET_US`]).
pub const PORT_PROCESS_WINDOW_US: u32 = PORT_PAN_FRAME_BUDGET_US - PORT_THREAD_WINDOW_US;

/// This exists only in Avenue (live play): the prefetch spiral window while streaming visible cells
/// behind an instant neighbour VRAM proxy ([`ModelBackgroundLoader::port_proxy_swap`]), in µs.
pub const PORT_PROXY_THREAD_WINDOW_US: u32 = 4_000;

/// This exists only in Avenue (live play): the model-building window while streaming visible cells
/// behind an instant neighbour VRAM proxy ([`ModelBackgroundLoader::port_proxy_swap`]), in µs.
/// Paired with [`PORT_PROXY_THREAD_WINDOW_US`], each proxy-swap frame stays around 60+ FPS with
/// zero freeze while converging to crisp native textures in ~100-200 ms.
pub const PORT_PROXY_PROCESS_WINDOW_US: u32 = 12_000;

/// This exists only in Avenue (B0444): the load progress (the prefetch's `sqrt((2*ring)^2 - cells)
/// / (view radius + 1)`, `progress`) past which the spiral has left the screen. Progress 1.0 is the
/// spiral's ring at half the screen's diagonal cell width (`fDiagonalScreenCellsPerPixel` ×
/// viewport width); the margin covers the screen's corners and the cells a tall building on a ring
/// further out still draws into the view.
pub const PORT_VISIBLE_PROGRESS: f32 = 1.25;

/// This exists only in Avenue (B0444): the slice of a live tick that stages the cells on screen after a zoom, rotation or new view (see [`ModelBackgroundLoader::port_stage_tick`]), in the timer's µs.
/// Swapping each occupant's models cell by cell lets frames be presented in between: half the screen shows the old zoom and half the new, a spiral creeping outwards (the 'zoom wave'). In the game the screen's cells are staged instead: each tick queues them and loads their model resources into the cross-zoom memo ([`PortResourceMemo::prewarm`]) within this slice, without touching any occupant, so the screen keeps the uniform previous scene. When the whole screen is staged the swaps are committed in one tick ([`ModelBackgroundLoader::port_stage_commit`]) and the renderer redraws the view once.
pub const PORT_STAGE_SLICE_US: u32 = 4_000;

/// This exists only in Avenue (B0444): the most a staging may last before its swaps are committed
/// anyway (a very dense or very large screen), in the timer's µs from the load's start. Generous on
/// purpose: a cap that fires mid-screen splits the swap into several visible waves (at 400 ms a
/// dense zoom on a 2056x1164 screen broke into 10-15 commits of 150-245 ms each), while staging
/// ticks stay inside [`PORT_STAGE_SLICE_US`] however long the staging lasts.
pub const PORT_STAGE_CAP_US: u32 = 2_500_000;

/// This exists only in Avenue (B0444): how many queued cells the zoom staging may hold while the spiral is still on screen, in place of `maxLoadedCells` (1000 with the default tunables and on retail data).
/// The swap drains the queue cell by cell, so 1000 pending cells were never a limit there. The staging keeps every on-screen cell queued until its one commit, and a large screen at a far zoom has several thousand of them. With 1000 the queue filled before the spiral left the screen, and the staging committed (and the screen swapped) once per 1000 cells. This larger cap applies only in the staging ([`ModelBackgroundLoader::port_cell_cap`]); off the screen, and always in the deterministic mode, the cap is `maxLoadedCells`.
pub const PORT_STAGE_MAX_CELLS: u32 = 32_768;

/// This exists only in Avenue (live play): the safety cap of the zoom's dry cut
/// ([`ModelBackgroundLoader::port_dry_cut_zoom_commit`]), in the timer's µs: when neither the
/// target slot nor a neighbour proxy slot is resident (initial city load or first visit to a new
/// rotation), queueing and preparing the on-screen cells inside `PostViewZoom` stops here and the
/// non-blocking staging ticks finish the job, preventing 250-350 ms freezes on dense cold loads.
pub const PORT_DRY_CUT_CAP_US: u32 = 100_000;

/// This exists only in Avenue (live play): the most deferred off-screen cells (see
/// [`ModelBackgroundLoader::port_feed_deferred_cells`]) the queue `port_cells_queued` holds at
/// once; topped up
/// every tick, and built by the original's `ProcessLoadedCells` within its window.
pub const PORT_DEFERRED_FEED_CELLS: usize = 256;

/// This exists only in Avenue (B0444): the slice of an idle live tick that warms the cross-zoom
/// memo for the other zoom levels (see [`ModelBackgroundLoader::port_prewarm_tick`]), in the
/// timer's µs; well inside a 120 Hz frame (8.33 ms).
pub const PORT_PREWARM_SLICE_US: u32 = 2_500;

/// This exists only in Avenue (B0444): the idle prewarm stops before the memo reaches this many keys,
/// so warming a far
/// zoom never fills [`PORT_MEMO_MAX_MODELS`] and makes the memo start over (which would drop the
/// current and the nearest zooms the prewarm warmed first).
pub const PORT_PREWARM_MEMO_HEADROOM: usize = PORT_MEMO_MAX_MODELS * 3 / 4;

/// This exists only in Avenue (B0444): how long a staging tick may run on when everything it
/// prepared was already
/// warm (no model loaded, no texture warmed: memo hits only), in the timer's µs from the tick's
/// start. A warm screen then stages and commits in the tick the zoom started, instead of showing the
/// stretched old zoom for the several [`PORT_STAGE_SLICE_US`] ticks a cold one needs.
pub const PORT_STAGE_WARM_SLICE_US: u32 = 25_000;

/// This exists only in Avenue (B0444): the most model keys [`PortResourceMemo`] keeps across zoom
/// levels (a few hundred per zoom and rotation on a dense city); past it the memo starts over, so a
/// long session that visits every zoom and rotation never holds more than this many resources
/// alive. 8192: a city with 3200+ models across all five zooms overflowed 4096 and the memo started
/// over.
pub const PORT_MEMO_MAX_MODELS: usize = 8_192;

type PortMemoModels = std::collections::BTreeMap<(u32, u32, u32), Option<Rc<dyn ResModelInterface>>>;
type PortDryCutLists = std::collections::HashMap<(i32, i32), Vec<Rc<dyn OccupantInterface>>>;

/// This exists only in Avenue (B0444): a memo of the resource manager's model lookup for the models one load builds: from the start of a load to the next `clear_resource_set`, and read only while the model building builds models.
/// Neighbouring occupants share models (the same building, tree or prop type), so the ~30000 occupants a zoom change rebuilds on Kensington asked the resource manager ~45000 times for a few hundred keys. The memo answers with the very object the manager gave the first time. It takes the place of the per-load resource set, which the prefetch filled with the same resources (see [`ModelBackgroundLoader::port_prefetch_resources`]) and which held each of them until `clear_resource_set` too, so no resource lives longer and none is created twice. Keys the manager did not have are remembered as such for the load (the packed files do not change during a game). Render-side only; off in the deterministic mode and outside the model building (an occupant created during play asks the manager directly).
/// Cross-zoom (live play only, [`Self::set_persistent`]): the answers outlive `clear_resource_set`, so the built models of every zoom and rotation visited stay in RAM, and a zoom back (5 -> 1 -> 5) asks the manager nothing and never re-reads a 3D the manager may have dropped meanwhile. The memo holds only the shared, immutable model resources (keyed by their TGI), never an occupant's model instance: each occupant still gets a fresh instance, with its own transform, owner, lot-state layers and highlight, so a demolished or newly lit building can never show a stale model. Bounded by [`PORT_MEMO_MAX_MODELS`] and dropped whole by [`Self::clear`] on the loader's shutdown (city close), a lighting change and the low-memory unload.
#[derive(Default)]
pub struct PortResourceMemo {
    /// On while `ProcessLoadedCells` builds models: only then does `AddModel` read the memo.
    pub building: BuildFlag,
    /// The plain-data part of the memo (flags, counters, the warmed-texture set) behind one cell.
    st: RefCell<PortMemoState>,
    /// The remembered models: shared resource handles, so this part cannot be plain data.
    models: RefCell<PortMemoModels>,
}

/// The plain-data core of [`PortResourceMemo`]: owned values only, so it is `Send + Sync`.
#[derive(Debug, Default)]
pub struct PortMemoState {
    /// On in the game (`Init` outside the deterministic mode).
    pub enabled: bool,
    /// On in the game: the answers survive `ClearResourceSet` (see the memo's doc).
    pub persistent: bool,
    /// The `(texture id, model group)` pairs whose FSH textures the staging and the prewarm have
    /// already warmed into the texture factory's free pool
    /// ([`ModelBackgroundLoader::port_prewarm_occupant`]), so no texture is warmed twice. Dropped
    /// with the models ([`PortResourceMemo::clear`]: city close, day/night flip, low memory, the bound).
    pub textures_seen: std::collections::HashSet<(u32, u32)>,
    /// This exists only in Avenue (B0444): prewarms that found their key already remembered (a warm
    /// screen's staging; see [`ModelBackgroundLoader::port_stage_limit_us`]).
    pub hits: u64,
    /// How many [`PortMemoUncapped`] guards are alive: while any is, the bound does not apply.
    pub uncapped: u32,
}

/// An on/off flag that can be read and flipped through `&self` and is `Send + Sync` (an atomic, not a `Cell`).
#[derive(Debug, Default)]
pub struct BuildFlag(std::sync::atomic::AtomicBool);

impl BuildFlag {
    /// The current value.
    pub fn get(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Stores `on`.
    pub fn set(&self, on: bool) {
        self.0.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Stores `on` and returns the previous value.
    pub fn replace(&self, on: bool) -> bool {
        self.0.swap(on, std::sync::atomic::Ordering::Relaxed)
    }
}

/// Lifts [`PORT_MEMO_MAX_MODELS`] while alive. The city-load prebuild visits every zoom in one go,
/// and starting the memo over in the middle of it made it load the same models again. Dropping the
/// last guard trims the memo back to the bound.
pub struct PortMemoUncapped(Rc<PortResourceMemo>);

impl Drop for PortMemoUncapped {
    fn drop(&mut self) {
        let memo = &self.0;
        let last = {
            let mut st = memo.st.borrow_mut();
            st.uncapped = st.uncapped.saturating_sub(1);
            st.uncapped == 0
        };
        if last {
            let dropped = trim_memo(&mut memo.models.borrow_mut(), PORT_MEMO_MAX_MODELS);
            // Released after the borrow ends.
            drop(dropped);
        }
    }
}

/// Removes entries until at most `cap` are left, first the resources only the memo still holds,
/// then (when that is not enough) in key order. Returns the removed resources for the caller to
/// release.
fn trim_memo<K: Ord + Copy, T: ?Sized>(
    models: &mut std::collections::BTreeMap<K, Option<Rc<T>>>,
    cap: usize,
) -> Vec<Option<Rc<T>>> {
    let excess = models.len().saturating_sub(cap);
    if excess == 0 {
        return Vec::new();
    }
    let unused = |v: &Option<Rc<T>>| v.as_ref().is_some_and(|r| Rc::strong_count(r) == 1);
    let mut keys: Vec<K> = models.iter().filter(|(_, v)| unused(v)).map(|(&k, _)| k).take(excess).collect();
    let rest = excess - keys.len();
    keys.extend(models.iter().filter(|(_, v)| !unused(v)).map(|(&k, _)| k).take(rest));
    keys.iter().filter_map(|k| models.remove(k)).collect()
}

impl PortResourceMemo {
    /// Suspends the bound until the returned guard drops, see [`PortMemoUncapped`].
    pub fn uncapped(self: &Rc<Self>) -> PortMemoUncapped {
        self.st.borrow_mut().uncapped += 1;
        PortMemoUncapped(self.clone())
    }

    /// Starts the memo over when it is full and the bound applies.
    fn make_room(&self) {
        if self.st.borrow().uncapped == 0 && self.len() >= PORT_MEMO_MAX_MODELS {
            self.clear();
        }
    }

    /// Turns the memo on (the game) or off (the deterministic mode, the tests' default).
    pub fn set_enabled(&self, on: bool) {
        self.st.borrow_mut().enabled = on;
        if !on {
            self.clear();
        }
    }

    pub fn enabled(&self) -> bool {
        self.st.borrow().enabled
    }

    /// Keeps the answers across loads (the game's cross-zoom cache) or drops them with each
    /// `ClearResourceSet` (the per-load memo).
    pub fn set_persistent(&self, on: bool) {
        self.st.borrow_mut().persistent = on;
    }

    pub fn persistent(&self) -> bool {
        self.st.borrow().persistent
    }

    /// The end of a load (`clear_resource_set`): the per-load memo forgets every answer, while the cross-zoom one keeps them for the next zoom.
    pub fn end_load(&self) {
        if !self.st.borrow().persistent {
            self.clear();
        }
    }

    /// Forgets every answer; the resources it held are released after the borrow ends.
    pub fn clear(&self) {
        let models = std::mem::take(&mut *self.models.borrow_mut());
        drop(models);
        self.st.borrow_mut().textures_seen.clear();
    }

    /// The model remembered for `key` (`None` for a key not remembered or remembered as missing).
    pub fn model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        self.models.borrow().get(&(key.type_id, key.group_id, key.instance_id)).cloned().flatten()
    }

    /// Runs `f` on the warmed-texture set. The set is moved out for the call, so no memo borrow is held while `f`
    /// calls into the texture factory (which could ask the memo something); what `f` adds is kept.
    pub fn with_textures_seen<R>(&self, f: impl FnOnce(&mut std::collections::HashSet<(u32, u32)>) -> R) -> R {
        let mut seen = std::mem::take(&mut self.st.borrow_mut().textures_seen);
        let out = f(&mut seen);
        let mut st = self.st.borrow_mut();
        seen.extend(st.textures_seen.drain());
        st.textures_seen = seen;
        out
    }

    /// The number of textures warmed since the last [`Self::clear`].
    pub fn textures_warmed(&self) -> usize {
        self.st.borrow().textures_seen.len()
    }

    /// What the staging compares to tell a warm tick (memo hits only) from a cold one: the keys
    /// remembered, the textures warmed and the prewarm hits.
    pub fn warmth_mark(&self) -> (usize, usize, u64) {
        (self.len(), self.textures_warmed(), self.st.borrow().hits)
    }

    /// The number of keys remembered.
    pub fn len(&self) -> usize {
        self.models.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `AddModel`'s `GetResource` of a ResModelInterface: through the memo only while
    /// `ProcessLoadedCells` builds models.
    pub fn res_model(
        &self,
        key: &PersistResourceKey,
        load: impl FnOnce() -> Option<Rc<dyn ResModelInterface>>,
    ) -> Option<Rc<dyn ResModelInterface>> {
        if !self.enabled() || !self.building.get() {
            return load();
        }
        let k = (key.type_id, key.group_id, key.instance_id);
        if let Some(hit) = self.models.borrow().get(&k) {
            return hit.clone();
        }
        // No borrow is held while the manager loads (it may re-enter).
        let v = load();
        self.make_room();
        self.models.borrow_mut().insert(k, v.clone());
        v
    }

    /// This exists only in Avenue (B0444): loads `key` into the memo outside `ProcessLoadedCells`
    /// (the zoom staging
    /// and the idle prewarm), so a later `AddModel` of the same key is a hit. Only with the memo on
    /// (the game); it stores exactly what [`Self::res_model`] would have, so the model `AddModel`
    /// gets is the same. Returns whether the key was not remembered yet.
    pub fn prewarm(&self, key: &PersistResourceKey, load: impl FnOnce() -> Option<Rc<dyn ResModelInterface>>) -> bool {
        if !self.enabled() {
            return false;
        }
        let k = (key.type_id, key.group_id, key.instance_id);
        if self.models.borrow().contains_key(&k) {
            self.st.borrow_mut().hits += 1;
            return false;
        }
        let v = load();
        self.make_room();
        self.models.borrow_mut().insert(k, v);
        true
    }
}

/// This exists only in Avenue (B0444): turns `AddModel`'s use of the memo on for the scope of a
/// `ProcessLoadedCells` call (restored on exit, so a nested call keeps it on).
struct MemoBuilding<'a> {
    memo: &'a PortResourceMemo,
    was: bool,
}

impl<'a> MemoBuilding<'a> {
    fn new(memo: &'a PortResourceMemo) -> Self {
        let was = memo.building.replace(true);
        Self { memo, was }
    }
}

impl Drop for MemoBuilding<'_> {
    fn drop(&mut self) {
        self.memo.building.set(self.was);
    }
}

/// Timer (sizeof 0x18): only the units (the framework does not have Timer yet).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TimerUnits(pub u32);

/// A task record, 36 bytes, as the begin and refocus code uses it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Task {
    /// 0 means free for the refocus.
    pub state: i32,
    /// `BeginLoadTask` writes 1.
    pub progress_state: i32,
    /// A float. The prefetch writes it, and `ProcessLoadedCells` reads the first node's value; the refocus writes
    /// 0.
    pub progress: f32,
    /// The load rectangle.
    pub rect: GridRect<i32>,
    /// The center cell.
    pub center: GridPoint<i32>,
    /// Everything from here on is not read by these functions.
    pub tail_24: i32,
}

/// Hasher for resource pointers: the pointer shifted right by 3 bits.
pub struct ResourcePtrHash;

impl LibcxxHash<ByAddress<Rc<dyn PersistResourceInterface>>> for ResourcePtrHash {
    fn hash(key: &ByAddress<Rc<dyn PersistResourceInterface>>) -> usize {
        (key.address() as usize) >> 3
    }
}

/// Exists only in Avenue (live play): [`ModelBackgroundLoader::port_cell_on_screen`]'s lookups
/// (the view utilities, the terrain, a viewport with an area) done once for a whole dry cut's
/// cells.
struct PortScreenTest {
    vu: Rc<crate::view_utilities::ViewUtilitiesCell>,
    terrain: Rc<dyn av_iface::TerrainInterface>,
    w: i32,
    h: i32,
}

impl PortScreenTest {
    /// `None` without view utilities, a terrain or a viewport: every cell is on screen.
    fn new() -> Option<Self> {
        let vu = crate::view_utilities::ViewUtilitiesCell::concrete(&ctx().try_view_utilities()?)?;
        let terrain = ctx().try_terrain()?;
        let (w, h) = {
            let v = vu.0.borrow();
            (v.viewport_width, v.viewport_height)
        };
        (w > 0 && h > 0).then_some(Self { vu, terrain, w, h })
    }

    fn on_screen(&self, cell: GridPoint<i32>) -> bool {
        let (x, z) = ((cell.x * 16).to_f32_lossy(), (cell.y * 16).to_f32_lossy());
        let alt = self.terrain.get_altitude(x + 8.0, z + 8.0);
        let min = [x - 32.0, alt - 64.0, z - 32.0];
        let max = [x + 48.0, alt + 384.0, z + 48.0];
        // Rotation outside 0..3 writes nothing: the whole viewport, i.e. on screen.
        let (mut lo, mut hi) = ([0i32; 2], [self.w, self.h]);
        self.vu.0.borrow().project_bounding_box_to_viewport_rectangle(&min, &max, &mut lo, &mut hi);
        crate::render_3d::port_rect_in_viewport(lo, hi, self.w, self.h)
    }
}

/// ModelBackgroundLoader (sizeof 0x280).
pub struct ModelBackgroundLoader {
    /// Whether the loader has been initialized.
    pub initialized: bool,
    /// The reference count.
    pub ref_count: i32,
    pub last_cell_x: i32,
    pub last_cell_z: i32,
    /// The model maker, set up in `init`.
    pub model_maker: Option<Rc<crate::model_maker::ModelMaker>>,
    /// The resource manager.
    pub resource_manager: Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>,
    /// The occupant manager and the simulator, set up in `init`.
    pub occupant_manager: Option<Rc<dyn OccupantManagerInterface>>,
    pub simulator: Option<Rc<dyn SimulatorInterface>>,
    /// Whether the load is suspended.
    pub suspended: bool,
    pub simulator_paused: bool,
    pub timer_48: crate::timer::Timer,
    pub timer_60: crate::timer::Timer,
    pub byte_78: bool,
    pub lock: CriticalSection,
    /// A list of tasks.
    pub tasks: Vec<Task>,
    /// Set to 1.0 in the constructor (0x3f800000).
    pub progress_bits: u32,
    /// A list of main-thread messages.
    pub main_thread_messages: Vec<i32>,
    /// Whether there are messages.
    pub has_messages: bool,
    pub zoom: i32,
    pub rotation: u32,
    pub view_radius_cells: i32,
    /// The center of the load, x and z.
    pub center_x: i32,
    pub center_z: i32,
    /// The next point, x and z.
    pub next_x: i32,
    pub next_z: i32,
    /// The load rectangle.
    pub load_rect: GridRect<i32>,
    /// The direction (1 = increasing).
    pub direction: u8,
    pub step: i32,
    pub spiral_state_100: u8,
    pub spiral_state_101: u8,
    pub spiral_state_102: u8,
    pub ring: i32,
    /// A list of points.
    pub loaded_cells: Vec<GridPoint<i32>>,
    pub word_120: u32,
    /// A set of persist resources, with its maximum load factor kept as the set's own setting.
    pub resources: UnorderedSet<ByAddress<Rc<dyn PersistResourceInterface>>, ResourcePtrHash>,
    /// The zoom and rotation occupant filter, set up in `init`.
    pub zoom_rotation_filter: Option<Rc<crate::model_maker_utils::ZoomRotationModelChangeOccupantFilter>>,
    pub load_occupants_enabled: bool,
    /// The seven curves.
    pub curves: [ResponseCurve; 7],
    /// A list of 5 unsigned integers.
    pub expand_min_cells: Vec<u32>,
    /// A list of 5 floats.
    pub expand_memory_factors: Vec<f32>,
    pub max_loaded_cells: u32,
    pub resume_progress_threshold: f32,
    pub tunables_mode: u32,
    /// Exists only in Avenue (B0444): the live-play loader (pan yield, zoom staging, idle prewarm).
    /// False in the constructor and in the deterministic mode: one original tick per animation
    /// tick.
    pub port_live: bool,
    /// Exists only in Avenue (B0444): the most a thread function call may run, in the timer's µs. 0
    /// (the constructor) keeps the original's curve untouched; [`Self::init`] sets
    /// [`PORT_THREAD_WINDOW_US`] in the game.
    pub port_thread_window_us: u32,
    /// Exists only in Avenue (B0444): the most a `ProcessLoadedCells` call may run, in the timer's
    /// µs. 0 (the constructor) keeps the original's stop rule; [`Self::init`] sets
    /// [`PORT_PROCESS_WINDOW_US`].
    pub port_process_window_us: u32,
    /// Exists only in Avenue (B0444): cells the current load's spiral has queued (`loaded_cells`
    /// pushes) since the load started or was refocused.
    pub port_cells_queued: u64,
    /// Exists only in Avenue (B0444): cells of the current load whose models `ProcessLoadedCells`
    /// has built.
    pub port_cells_built: u64,
    /// Exists only in Avenue (B0444): [`Self::port_cells_queued`] when the spiral's progress first
    /// passed [`PORT_VISIBLE_PROGRESS`]: the cells on screen. `None` while the spiral is still on
    /// screen.
    pub port_visible_cells: Option<u64>,
    /// Exists only in Avenue (B0444): the resource memo shared with the model maker (see
    /// [`PortResourceMemo`]); [`Self::init`] takes the model maker's and turns it on in the game.
    pub port_memo: Rc<PortResourceMemo>,
    /// Exists only in Avenue (B0444): whether the continue step prefetches each queued occupant's model
    /// resources (`load_resources_for_occupant`). True in the constructor (the deterministic mode);
    /// [`Self::init`] clears it in the game.
    /// A separate-thread prefetch would take the disk reads and 3D parsing off the main thread. Here both
    /// stages run on the main thread in the same animation tick, and adding a model asks for every resource
    /// the prefetch has just loaded. With the prefetch on, a fifth of each tick went to that second lookup
    /// (measured on Kensington), time the cells on screen waited for. Off, the spiral still queues the same
    /// cells in the same order at the same cost per cell (the cost curve for a cell with occupants), and
    /// adding a model loads each one where a main-thread load would have found it already loaded;
    /// [`PortResourceMemo`] holds the resources until `clear_resource_set`, as the set did.
    pub port_prefetch_resources: bool,
    /// Exists only in Avenue (B0444): times the staging or prewarm slice of one tick (unit 3, µs).
    pub port_pass_timer: crate::timer::Timer,
    /// Exists only in Avenue (B0444): the staging slice ([`PORT_STAGE_SLICE_US`] in the game, 0 =
    /// no staging).
    pub port_stage_slice_us: u32,
    /// Exists only in Avenue (B0444): the staging's safety cap ([`PORT_STAGE_CAP_US`] in the game).
    pub port_stage_cap_us: u32,
    /// Exists only in Avenue (live play): the zoom's dry cut was skipped because the renderer holds
    /// a clean retained scene of it
    /// ([`crate::render_3d::Render3D::port_has_cached_zoom_scene`]) or a neighbour proxy
    /// slot ([`Self::port_proxy_swap`]): no staging, the background ticks swap the grid under the
    /// renderer's swap scope.
    pub port_vram_swap: bool,
    /// Exists only in Avenue (live play): the cells already built for the current zoom and
    /// rotation. A pan's new spiral skips them ([`Self::continue_load_task`]) and a pan whose view
    /// they all cover starts no load ([`Self::port_view_built`]).
    pub port_built_cells: port_built_cells::PortBuiltCells,
    /// Exists only in Avenue (live play): the zoom's dry cut was skipped using a neighbour VRAM
    /// proxy slot ([`crate::render_3d::Render3D::port_find_proxy_zoom_scene`]); ticks stream
    /// only on-screen cells in tight budgeted slices and end the proxy swap as soon as visible
    /// cells finish so the next frame captures the crisp native slot.
    pub port_proxy_swap: bool,
    /// Exists only in Avenue (live play): alternates off-screen trickle ticks with adjacent-zoom
    /// prewarm ticks once the current zoom's visible screen is already done.
    port_prewarm_interleave: bool,
    /// Exists only in Avenue (B0444): how many of the queued cells (`loaded_cells`, from the front)
    /// the staging has prepared. Only cells and counters are staged, never an occupant: the commit
    /// asks the occupant manager again, so a demolished occupant is never touched.
    pub port_stage_prepared: usize,
    /// Exists only in Avenue (B0444): a staging is running (its cap timer is going).
    pub port_stage_started: bool,
    /// Exists only in Avenue: times the staging from the load's start (unit 3, µs).
    pub port_stage_timer: crate::timer::Timer,
    /// Exists only in Avenue: the idle prewarm slice ([`PORT_PREWARM_SLICE_US`] in the game, 0 =
    /// off).
    pub port_prewarm_us: u32,
    /// Exists only in Avenue: the zoom levels still to prewarm at the current rotation, front
    /// first.
    pub port_prewarm_targets: Vec<i32>,
    /// Exists only in Avenue: the prewarm spiral of the front target and its last ring.
    pub port_prewarm_spiral: Option<(::av_automata::watercraft::SpiralIterator, i32)>,
    /// Exists only in Avenue: the prewarm's own zoom/rotation filter (the load's
    /// `zoom_rotation_filter` stays as is).
    pub port_prewarm_filter: Option<Rc<crate::model_maker_utils::ZoomRotationModelChangeOccupantFilter>>,
    /// Exists only in Avenue: cells the prewarm has visited (diagnostics and tests).
    pub port_prewarm_cells: u64,
    /// Exists only in Avenue: the last load's rectangle, center and viewport width (for the
    /// prewarm).
    pub port_view: (GridRect<i32>, GridPoint<i32>, u32),
    /// Exists only in Avenue: on while [`Self::port_stage_commit`] builds the staged cells: every
    /// queued cell is built in that one call.
    pub port_committing: bool,
    /// Exists only in Avenue: the texture binding factory whose free pool the staging and the
    /// prewarm warm the models' FSH textures into; [`Self::init`] sets it in live play only
    /// (`None`: no texture warming, the constructor and the deterministic mode).
    pub port_texture_factory: Option<Rc<::av_scene3d::com::TextureBindingFactoryCom>>,
    /// Exists only in Avenue: the slice of the running staging or prewarm pass
    /// ([`Self::port_pass_timer`]),
    /// checked before each texture warmed; 0 outside a pass (no limit).
    pub port_pass_slice_us: u32,
    /// Exists only in Avenue: the background pre-decode queue
    /// ([`port_predecode::PortAsyncPredecode`]): QFS decompression and 3D/FSH header checks off
    /// the main thread. [`Self::init`] creates it in live play only (never in the deterministic
    /// mode or the tests); [`Self::shutdown`] joins it.
    pub port_predecode: Option<port_predecode::PortAsyncPredecode>,
    /// Exists only in Avenue (live play): the prewarm's look-ahead spiral
    /// ([`Self::port_predecode_ahead_tick`]): the same spiral as [`Self::port_prewarm_spiral`], its
    /// last ring, its zoom, and how many cells it runs ahead of the prewarm. `None` without the
    /// pre-decode worker.
    pub port_predecode_ahead: Option<(::av_automata::watercraft::SpiralIterator, i32, i32, u32)>,
    /// Exists only in Avenue (live play): the keys the look-ahead queued on the pre-decode worker
    /// and not yet answered (at most [`PORT_PREDECODE_IN_FLIGHT`]); answers are dropped once in,
    /// the shared decoded cache (`avenue::res::async_reader`) being what the game thread's reads
    /// hit.
    pub port_predecode_sent: Vec<port_predecode::PortTgi>,
    /// Exists only in Avenue (live play): cells of the current load the zoom's dry cut
    /// ([`Self::port_dry_cut_zoom_commit`]) found off screen ([`Self::port_cell_on_screen`]) and
    /// left out of its commit; built a few at a time by later ticks
    /// ([`Self::port_feed_deferred_cells`]). Emptied by a new load, a refocus, a cancel and
    /// `Shutdown`.
    pub port_deferred_offscreen_cells: std::collections::VecDeque<GridPoint<i32>>,
    /// Exists only in Avenue (live play): inside one [`Self::port_dry_cut_zoom_commit_with`] call,
    /// the occupants the spiral's occupant query found per queued cell, so the commit right after
    /// (same cell, same filter `zoom_rotation_filter`) reads them instead of asking the occupant
    /// manager again; the commit passes each through the filter again, as the query would. `None`
    /// outside that call (a staging spread over ticks asks again: the simulator may have run in
    /// between).
    port_dry_cut_lists: Option<PortDryCutLists>,
    /// Exists only in Avenue (live play): how many cells of the current load went to
    /// [`Self::port_deferred_offscreen_cells`]; they count as handled for
    /// [`Self::port_visible_loading`]
    /// (they are not on screen).
    pub port_cells_deferred: u64,
    /// Exists only in Avenue (live play): deferred cells fed to the front of `loaded_cells` and not
    /// yet built, and [`Self::port_cells_built`] when that was last counted (see
    /// [`Self::port_feed_deferred_cells`]).
    pub port_deferred_fed: (usize, u64),
}

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_f32;

/// Reads the property's values as `RefUint32`s, `GetCount` of them, into the vector.
fn prop_vec_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    out.clear();
    out.extend(v.uint32_values());
    true
}

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, `std::vector`<float>&).
fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    out.clear();
    out.extend(v.float32_values());
    true
}

/// Evaluates a response curve at `x` through `::av_lib::response_curve` (the av_iface one does not have it yet), with the same points.
/// The av_lib curve built from the points is kept (keyed by the points' exact bit patterns) instead of rebuilt per call; the spiral and the model building evaluate these curves once per cell (measured: 18% of a zoom commit went to rebuilding them).
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    thread_local! {
        static CURVES: RefCell<CurveCache> = RefCell::new(CurveCache::default());
    }
    CURVES.with(|cache| cache.borrow_mut().output(c, x))
}

/// How many built curves [`CurveCache`] keeps before it drops the oldest.
const CURVE_CACHE_LEN: usize = 16;

/// One cached curve: the exact bit patterns of its points and the av_lib curve built from them.
type BuiltCurve = (Vec<(u32, u32)>, ::av_lib::response_curve::ResponseCurve);

/// The av_lib curves built from tunable response curves, newest last; plain owned data.
#[derive(Default)]
struct CurveCache {
    entries: Vec<BuiltCurve>,
}

impl CurveCache {
    /// The output of `c` at `x`, building (and remembering) its av_lib curve on the first use.
    fn output(&mut self, c: &ResponseCurve, x: f32) -> f32 {
        let same = |k: &[(u32, u32)]| {
            k.len() == c.data.len() && k.iter().zip(&c.data).all(|(k, d)| *k == (d.x.to_bits(), d.y.to_bits()))
        };
        if let Some((_, lc)) = self.entries.iter().find(|(k, _)| same(k)) {
            return lc.get_output_value(x);
        }
        let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
            c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
        let mut lc = ::av_lib::response_curve::ResponseCurve::new();
        lc.set_data(&pts);
        let out = lc.get_output_value(x);
        if self.entries.len() >= CURVE_CACHE_LEN {
            self.entries.remove(0);
        }
        self.entries.push((c.data.iter().map(|d| (d.x.to_bits(), d.y.to_bits())).collect(), lc));
        out
    }
}

use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// Diagonal screen-cells-per-pixel factors, five floats.
pub const DIAGONAL_SCREEN_CELLS_PER_PIXEL: [f32; 5] =
    [0.166_015_63, 0.088_867_19, 0.044921875, 0.01953125, 0.009765625];

/// The diagonal screen-cells-per-pixel factor of `zoom`; a zoom outside 0..=4 uses the nearest zoom's factor.
pub fn diagonal_cells_per_pixel(zoom: i32) -> f32 {
    let last = DIAGONAL_SCREEN_CELLS_PER_PIXEL.len() - 1;
    DIAGONAL_SCREEN_CELLS_PER_PIXEL[usize::try_from(zoom).map_or(0, |z| z.min(last))]
}

/// Shuts down if initialized; the vectors, the curves, the set, the list, the critical section and the timers are dropped with the fields.
impl Drop for ModelBackgroundLoader {
    fn drop(&mut self) {
        if self.initialized {
            self.shutdown();
        }
    }
}

impl Default for ModelBackgroundLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelBackgroundLoader {
    /// Creates the loader with timers in unit 3, an empty list, a 1.0 float field, the rectangle spanning the full coordinate range, direction 1, seven empty curves, and two vectors of five zeros.
    pub fn new() -> Self {
        Self {
            initialized: false,
            ref_count: 0,
            last_cell_x: 0,
            last_cell_z: 0,
            model_maker: None,
            resource_manager: None,
            occupant_manager: None,
            simulator: None,
            suspended: false,
            simulator_paused: false,
            timer_48: crate::timer::Timer::new(3),
            timer_60: crate::timer::Timer::new(3),
            byte_78: false,
            lock: CriticalSection::new(),
            tasks: Vec::new(),
            progress_bits: 0x3f80_0000,
            main_thread_messages: Vec::new(),
            has_messages: false,
            zoom: 0,
            rotation: 0,
            view_radius_cells: 1,
            center_x: 0,
            center_z: 0,
            next_x: 1,
            next_z: 0,
            load_rect: GridRect { x1: i32::MIN, y1: i32::MIN, x2: i32::MAX, y2: i32::MAX },
            direction: 1,
            step: 1,
            spiral_state_100: 0,
            spiral_state_101: 1,
            spiral_state_102: 0,
            ring: 0,
            loaded_cells: Vec::new(),
            word_120: 0,
            resources: UnorderedSet::new(),
            zoom_rotation_filter: None,
            load_occupants_enabled: true,
            curves: std::array::from_fn(|_| ResponseCurve::new()),
            expand_min_cells: vec![0; 5],
            expand_memory_factors: vec![0.0; 5],
            max_loaded_cells: 0,
            resume_progress_threshold: 0.0,
            tunables_mode: 0,
            port_live: false,
            port_thread_window_us: 0,
            port_process_window_us: 0,
            port_cells_queued: 0,
            port_cells_built: 0,
            port_visible_cells: None,
            port_memo: Rc::new(PortResourceMemo::default()),
            port_prefetch_resources: true,
            port_pass_timer: crate::timer::Timer::new(3),
            port_stage_slice_us: 0,
            port_stage_cap_us: 0,
            port_vram_swap: false,
            port_built_cells: port_built_cells::PortBuiltCells::default(),
            port_proxy_swap: false,
            port_prewarm_interleave: false,
            port_stage_prepared: 0,
            port_stage_started: false,
            port_stage_timer: crate::timer::Timer::new(3),
            port_prewarm_us: 0,
            port_prewarm_targets: Vec::new(),
            port_prewarm_spiral: None,
            port_prewarm_filter: None,
            port_prewarm_cells: 0,
            port_view: (GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }, GridPoint { x: 0, y: 0 }, 1024),
            port_committing: false,
            port_texture_factory: None,
            port_pass_slice_us: 0,
            port_predecode: None,
            port_predecode_ahead: None,
            port_predecode_sent: Vec::new(),
            port_deferred_offscreen_cells: std::collections::VecDeque::new(),
            port_dry_cut_lists: None,
            port_cells_deferred: 0,
            port_deferred_fed: (0, 0),
        }
    }

    /// Increments the count with no overflow check, so `i32::MAX` wraps to `i32::MIN`.
    pub fn add_ref(&mut self) -> i32 {
        self.ref_count = self.ref_count.wrapping_add(1);
        self.ref_count
    }

    /// Releasing does not free at zero; the owner's drop does that.
    pub fn release(&mut self) -> i32 {
        self.ref_count = self.ref_count.wrapping_sub(1);
        self.ref_count
    }

    /// Only the one interface ID is accepted.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        iid == 1
    }

    pub fn suspend_loading(&mut self) {
        self.suspended = true;
    }

    pub fn resume_loading(&mut self) {
        self.suspended = false;
    }

    /// Reads the tunables. First it sets the default curves (two points at x = 0 and 2), the vectors {8,8,6,6,4} and zeros, 1000 and 0.7. Then, if `tunables_mode` is in 1..=3, it fetches the tunables exemplar (type/group `0x7a4a8458_6534284a`, base instance `0x0b579c20` plus `tunables_mode`) from the resource manager and applies it.
    pub fn read_tunable_values(&mut self) -> bool {
        self.try_read_tunable_values().is_ok()
    }

    /// [`Self::read_tunable_values`] with the reason it did not apply: the defaults are always set; an error means the
    /// tunables exemplar was not applied.
    pub fn try_read_tunable_values(&mut self) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        self.set_default_tunables();
        let rm =
            ::av_res::exemplar_cache::sp_rm_slots().ok_or(LoadError::MissingRequiredObject("the resource manager"))?;
        let key = PersistResourceKey {
            type_id: TUNABLES_TYPE,
            group_id: TUNABLES_GROUP,
            instance_id: self.tunables_instance(),
        };
        let res =
            rm.get_resource(&key, IID_RES_EXEMPLAR).ok_or(LoadError::MissingRequiredObject("the tunables resource"))?;
        let ex =
            res.role::<dyn ResExemplarInterface>().ok_or(LoadError::MissingRequiredObject("the tunables exemplar"))?;
        let h = ex.as_isc_property_holder().ok_or(LoadError::MissingRequiredObject("the tunables property holder"))?;
        if self.apply_tunables(&*h) { Ok(()) } else { Err(LoadError::InvalidData("the last tunable property")) }
    }

    /// The tunables instance ID: `tunables_mode` added to the base instance, checked as an unsigned range test so that only modes 1..=3 apply.
    pub fn tunables_instance(&self) -> u32 {
        if self.tunables_mode.wrapping_sub(1) < 3 {
            self.tunables_mode.wrapping_add(TUNABLES_INSTANCE)
        } else {
            TUNABLES_INSTANCE
        }
    }

    /// The defaults applied before the exemplar is read.
    pub fn set_default_tunables(&mut self) {
        self.load_occupants_enabled = true;
        const YS: [f32; 7] = [16384.0, 65536.0, 400000.0, 100.0, 1.0, 0.1, 1.0];
        for (c, y) in self.curves.iter_mut().zip(YS) {
            c.set_response_curve_data(&[GridPoint { x: 0.0, y }, GridPoint { x: 2.0, y }]);
        }
        self.expand_min_cells[..5].copy_from_slice(&[8, 8, 6, 6, 4]);
        self.expand_memory_factors[..5].copy_from_slice(&[0.0; 5]);
        self.max_loaded_cells = 1000;
        self.resume_progress_threshold = 0.7;
    }

    /// Applies the exemplar's properties: the bool at `0x0b579c20`, the curves `0x0b579c21` to `0x0b579c26` (only those present), the u32 vectors `0x0b579c28`, `0x0b579c29` and `0x0b579c2a`, and the float `0x0b579c2b` (a negative value becomes 0). Returns the result of the last property read.
    pub fn apply_tunables(&mut self, h: &dyn PropertyHolderInterface) -> bool {
        prop_bool(h, 0x0b57_9c20, &mut self.load_occupants_enabled);
        for (i, c) in self.curves.iter_mut().take(6).enumerate() {
            if let Some(p) = h.get_property(0x0b57_9c21 + i.trunc::<u32>()) {
                c.set_response_curve_data_from_property(Some(&*p));
            }
        }
        prop_vec_u32(h, 0x0b57_9c28, &mut self.expand_min_cells);
        prop_vec_f32(h, 0x0b57_9c29, &mut self.expand_memory_factors);
        prop_u32(h, 0x0b57_9c2a, &mut self.max_loaded_cells);
        let r = prop_f32(h, 0x0b57_9c2b, &mut self.resume_progress_threshold);
        if self.resume_progress_threshold < 0.0 {
            self.resume_progress_threshold = 0.0;
        }
        r
    }

    /// Releases each resource in the table's order (the drop of each Rc, in that same order) and clears the set.
    pub fn clear_resource_set(&mut self) {
        // Exists only in Avenue: the per-load memo's answers go with the set they mirror; the
        // game's cross-zoom
        // memo keeps them for the next zoom (see `PortResourceMemo`).
        self.port_memo.end_load();
        if self.resources.is_empty() {
            return;
        }
        let all: Vec<_> = self.resources.iter().map(|r| r.0.clone()).collect();
        self.resources.clear();
        for r in all {
            drop(r);
        }
    }

    /// The shared computation for begin and refocus: normalizes the rectangle (x2 >= x1, y2 >= y1), takes the next point and the center, and sets the state. A center outside the rectangle gives the blocked state 2/15.
    fn begin_rect(&mut self, rect: GridRect<i32>, c: GridPoint<i32>) {
        let it = Self::new_spiral(rect, c, self.direction);
        self.set_spiral(&it);
    }

    /// Starts the spiral: normalizes the rectangle, begins at ring 0, takes the first leg towards `direction`, and blocks every side if the center is outside the rectangle (state 2/15).
    fn new_spiral(rect: GridRect<i32>, c: GridPoint<i32>, direction: u8) -> ::av_automata::watercraft::SpiralIterator {
        let mut r = rect;
        if r.x2 < r.x1 {
            r.x2 = r.x1;
        }
        if r.y2 < r.y1 {
            r.y2 = r.y1;
        }
        let d: i32 = if direction == 1 { 1 } else { -1 };
        let outside = r.y1 > c.y || r.x1 > c.x || r.x2 < c.x || r.y2 < c.y;
        ::av_automata::watercraft::SpiralIterator {
            cur_x: c.x,
            cur_z: c.y,
            leg_end_x: d.wrapping_add(c.x),
            leg_end_z: c.y,
            min_x: r.x1,
            min_z: r.y1,
            max_x: r.x2,
            max_z: r.y2,
            mode: direction,
            leg_len: d,
            state: if outside { 2 } else { 0 },
            axis: 1,
            blocked_mask: if outside { 15 } else { 0 },
            ring_counter: 0,
        }
    }

    pub fn begin_load_task(&mut self, task: &mut Task) {
        self.begin_rect(task.rect, task.center);
        task.progress_state = 1;
    }

    pub fn add_main_thread_message(&mut self, id: i32) {
        self.main_thread_messages.push(id);
        self.has_messages = true;
    }

    /// Under the lock, the first task with a zero first field takes the new rectangle and center, the vector of pending cells is emptied, and loading restarts from it.
    pub fn refocus_load_to_new_view_location(&mut self, rect: &GridRect<i32>, c: &GridPoint<i32>) {
        self.lock.lock();
        if let Some(i) = self.tasks.iter().position(|t| t.state == 0) {
            let t = &mut self.tasks[i];
            t.progress = 0.0;
            t.center = *c;
            t.rect = *rect;
            self.loaded_cells.clear();
            self.begin_rect(*rect, *c);
            self.port_reset_visible();
            // Exists only in Avenue: the view moved, so the prewarm starts over around it.
            self.port_view.0 = *rect;
            self.port_view.1 = *c;
            self.port_prewarm_restart();
        }
        self.lock.unlock();
    }

    /// If the placeable's model was already made for this zoom and rotation, does nothing. Otherwise gets the model IDs and loads each one through the resource manager's `GetResource` (IID `0x456b8f1d`): a new resource enters the set, and a repeated one is released.
    /// The resource manager is the one stored by `init`; no null test is made.
    pub fn load_resources_for_occupant(&mut self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32) {
        // Without a resource manager (before `init`) there is nothing to load from.
        let Some(rm) = self.resource_manager.clone().map(::av_res::exemplar_cache::rm_slots) else {
            return;
        };
        self.load_resources_with(occ, zoom, rotation, |key| {
            rm.get_resource(key, IID_MODEL_RESOURCE)?.role::<dyn PersistResourceInterface>()
        });
    }

    /// The body of `load_resources_for_occupant` with the `GetResource` call injected as a parameter.
    pub fn load_resources_with(
        &mut self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        mut get_resource: impl FnMut(&PersistResourceKey) -> Option<Rc<dyn PersistResourceInterface>>,
    ) {
        if let Some(p) = occ.get_placeable_object() {
            let z = p.get_zoom_levels_created_for().cast_unsigned();
            let r = p.get_rotations_created_for().cast_unsigned();
            if (z >> (zoom.cast_unsigned() & 31)) & 1 != 0 && (r >> (rotation.cast_unsigned() & 31)) & 1 != 0 {
                return;
            }
        }
        // The original takes the property holder and calls it with 0xe83a081d without using its result
        // (the list of four unsigned values comes right after).
        let _ = occ.as_property_holder();
        let mut ids: Vec<u32> = vec![0; 4];
        let mut type_id: u32 = 0x5ad0_e817;
        let mut group_id: u32 = 0xbadb_57f1;
        let mut orientation: u32 = 0;
        let mut state: i32 = 0;
        crate::model_maker_utils::get_occupant_orientation_and_state(&**occ, &mut orientation, &mut state);
        // Exists only in Avenue (Retina HiDPI LOD): the model ids the model maker will load
        // (`port_model_zoom`, the camera's zoom when off or in the deterministic mode).
        crate::model_maker_utils::get_all_model_instance_ids(
            &mut ids,
            None,
            occ,
            crate::model_maker::port_model_zoom(&**occ, zoom),
            rotation,
            state,
            false,
            orientation,
            &mut type_id,
            &mut group_id,
        );
        for &inst in &ids {
            if inst == 0 {
                continue;
            }
            let key = PersistResourceKey { type_id, group_id, instance_id: inst };
            let Some(res) = get_resource(&key) else { continue };
            let k = ByAddress(res);
            if self.resources.contains(&k) {
                // Release (slot 2) of the repeated one: the Rc's drop.
                drop(k);
            } else {
                self.resources.insert(k);
            }
        }
    }

    /// The `zoom_rotation_filter` viewed as an occupant filter (the same object).
    fn filter_rc(&self) -> Option<Rc<dyn OccupantFilterInterface>> {
        self.zoom_rotation_filter.clone().map(|f| f as Rc<dyn OccupantFilterInterface>)
    }

    /// The spiral iterator embedded in the task (48 bytes: its origin, rectangle, direction, state and ring), which `continue_load_task` steps through.
    fn spiral(&self) -> ::av_automata::watercraft::SpiralIterator {
        ::av_automata::watercraft::SpiralIterator {
            cur_x: self.center_x,
            cur_z: self.center_z,
            leg_end_x: self.next_x,
            leg_end_z: self.next_z,
            min_x: self.load_rect.x1,
            min_z: self.load_rect.y1,
            max_x: self.load_rect.x2,
            max_z: self.load_rect.y2,
            mode: self.direction,
            leg_len: self.step,
            state: self.spiral_state_100,
            axis: self.spiral_state_101,
            blocked_mask: self.spiral_state_102,
            ring_counter: self.ring,
        }
    }

    fn set_spiral(&mut self, it: &::av_automata::watercraft::SpiralIterator) {
        self.center_x = it.cur_x;
        self.center_z = it.cur_z;
        self.next_x = it.leg_end_x;
        self.next_z = it.leg_end_z;
        self.load_rect = GridRect { x1: it.min_x, y1: it.min_z, x2: it.max_x, y2: it.max_z };
        self.direction = it.mode;
        self.step = it.leg_len;
        self.spiral_state_100 = it.state;
        self.spiral_state_101 = it.axis;
        self.spiral_state_102 = it.blocked_mask;
        self.ring = it.ring_counter;
    }

    /// Advances the embedded spiral iterator and returns the next cell's x and z.
    fn spiral_next(&mut self) -> Option<(i32, i32)> {
        let mut it = self.spiral();
        let (mut x, mut z) = (0i32, 0i32);
        let r = it.get_next(&mut x, &mut z);
        self.set_spiral(&it);
        r.then_some((x, z))
    }

    /// Shuts down only if initialized: clears the initialized flag. If simulation is suspended, calls the simulator's hidden-resume and clears the suspended flag. Then clears the resource set and releases the resource manager, occupant manager, simulator, zoom/rotation filter and model maker, in that order. Always returns true.
    pub fn shutdown(&mut self) -> bool {
        if !self.initialized {
            return true;
        }
        self.initialized = false;
        if self.simulator_paused {
            if let Some(s) = &self.simulator {
                s.hidden_resume();
            }
            self.simulator_paused = false;
        }
        self.clear_resource_set();
        // Exists only in Avenue: the city closes, so the cross-zoom memo, the staging and the
        // prewarm go too.
        self.port_memo.clear();
        self.port_built_cells.clear();
        if let Some(mm) = &self.model_maker {
            mm.port_clear_occupant_cache();
        }
        self.port_stage_reset();
        self.port_vram_swap = false;
        self.port_proxy_swap = false;
        self.port_prewarm_interleave = false;
        self.port_deferred_offscreen_cells.clear();
        self.port_cells_deferred = 0;
        self.port_deferred_fed = (0, 0);
        self.port_prewarm_targets.clear();
        self.port_prewarm_spiral = None;
        drop(self.resource_manager.take());
        drop(self.occupant_manager.take());
        drop(self.simulator.take());
        drop(self.zoom_rotation_filter.take());
        drop(self.model_maker.take());
        // Exists only in Avenue: the pre-decode worker stops and is joined (its unanswered requests
        // go).
        if let Some(mut p) = self.port_predecode.take() {
            p.shutdown();
        }
        self.port_predecode_ahead = None;
        self.port_predecode_sent.clear();
        true
    }

    /// The tunables mode: 3 in driving mode (checked through the vehicle manager's driving-mode query), otherwise the render-properties int value for key 21. Neither source is checked for null.
    pub fn current_tunables_mode() -> i32 {
        let vm = ctx().vehicle_manager();
        if vm.is_driving_mode() { 3 } else { ctx().render_properties().int_value(21) }
    }

    /// Initializes once: if already initialized, returns true. Otherwise stores the tunables mode, reads the tunables, keeps the model maker (with an added reference), creates the zoom/rotation filter, and stores the resource manager, occupant manager and simulator. It also takes the city's last cell indices (cell count minus one in X and Z) without a null test.
    pub fn init(&mut self, mm: &Rc<crate::model_maker::ModelMaker>) -> bool {
        if self.initialized {
            return true;
        }
        self.tunables_mode = Self::current_tunables_mode().cast_unsigned();
        self.read_tunable_values();
        self.model_maker = Some(mm.clone());
        self.zoom_rotation_filter = Some(crate::model_maker_utils::ZoomRotationModelChangeOccupantFilter::new());
        self.resource_manager = ctx().try_rm();
        self.occupant_manager = ctx().try_occupant_manager();
        self.simulator = ctx().try_simulator();
        let city = ctx().city();
        self.last_cell_x = city.cell_count_x().wrapping_sub(1);
        self.last_cell_z = city.cell_count_z().wrapping_sub(1);
        // Exists only in Avenue: the live loader, except in the test kernel's deterministic mode,
        // which must keep the original's per-tick work.
        self.port_memo = mm.port_res_memo.clone();
        self.port_set_live(!framework::clock::deterministic());
        // Exists only in Avenue: the factory the models' textures are warmed into (live play only).
        self.port_texture_factory = if self.port_live {
            ctx().try_texture_binding_factory().and_then(|f| ::av_scene3d::com::TextureBindingFactoryCom::concrete(&f))
        } else {
            None
        };
        // Exists only in Avenue: the pre-decode worker (live play only; inline nowhere else, so no
        // thread).
        self.port_predecode = (self.port_live && port_predecode::port_predecode_threads_allowed())
            .then(port_predecode::PortAsyncPredecode::new);
        self.initialized = true;
        true
    }

    /// Exists only in Avenue (live play, city load): whether nothing is left to load at the current
    /// zoom and rotation (no task, queued cell, off-screen cell or message).
    pub fn port_load_done(&self) -> bool {
        self.tasks.is_empty()
            && self.loaded_cells.is_empty()
            && self.port_deferred_offscreen_cells.is_empty()
            && !self.has_messages
    }

    /// Exists only in Avenue (live play, city load): runs the loader's ticks until the current
    /// zoom's models are built over its whole load rectangle ([`Self::port_load_done`]) or `cap`
    /// elapses, for [`crate::render_3d::Render3D::port_prebuild_zoom_scenes`]. Returns the
    /// world region `[min_x, min_z, max_x, max_z]` the rectangle covers; None when it did not
    /// finish.
    pub fn port_load_all(&mut self, cap: std::time::Duration) -> Option<[f32; 4]> {
        let t0 = std::time::Instant::now();
        while !self.port_load_done() && t0.elapsed() < cap {
            self.process_background_thread_to_main_thread_communications();
        }
        let r = self.port_view.0;
        let m = |cells: i32| cells.to_f32_lossy() * 16.0;
        self.port_load_done().then(|| [m(r.x1), m(r.y1), m(r.x2.wrapping_add(1)), m(r.y2.wrapping_add(1))])
    }

    /// Exists only in Avenue (live play): whether a load of `(zoom, rotation)` over `rect` would
    /// build nothing: nothing is loading and every cell of the rectangle was already built for that
    /// zoom and rotation ([`Self::port_built_cells`]). A pan inside such a view needs no load.
    pub fn port_view_built(&self, zoom: i32, rotation: i32, rect: &GridRect<i32>) -> bool {
        self.port_live
            && self.initialized
            && self.tasks.is_empty()
            && self.loaded_cells.is_empty()
            && self.port_built_cells.is_for(zoom, rotation.cast_unsigned())
            && self.port_built_cells.covers(rect.x1, rect.y1, rect.x2, rect.y2)
    }

    /// Exists only in Avenue: forgets which cells were built (the models they hold were unloaded or
    /// rebuilt under another lighting mode): the next load builds every cell of its view again.
    pub fn port_forget_built_cells(&mut self) {
        self.port_built_cells.clear();
    }

    /// Exists only in Avenue: queues `key` on the pre-decode worker (see [`port_predecode`]). False
    /// without a worker (the deterministic mode, the tests, before `Init`) or when the key is
    /// already queued.
    pub fn port_predecode_request(
        &mut self,
        key: &PersistResourceKey,
        source: port_predecode::PortPredecodeSource,
    ) -> bool {
        let Some(p) = self.port_predecode.as_mut() else { return false };
        p.request((key.type_id, key.group_id, key.instance_id), source)
    }

    /// Exists only in Avenue: the pre-decoded entry of `key` if the worker has finished it (never
    /// waits).
    pub fn port_take_predecoded(&mut self, key: &PersistResourceKey) -> Option<port_predecode::PortPredecodeResult> {
        let p = self.port_predecode.as_mut()?;
        p.poll();
        p.take((key.type_id, key.group_id, key.instance_id))
    }

    /// Exists only in Avenue: turns the live-play loader on (the game) or off (the constructor's
    /// original):
    /// the per-tick budget ([`PORT_PAN_FRAME_BUDGET_US`]), the pan yield, the zoom staging
    /// ([`PORT_STAGE_SLICE_US`], [`PORT_STAGE_CAP_US`]), the idle prewarm
    /// ([`PORT_PREWARM_SLICE_US`]), the
    /// cross-zoom memo and the prefetch without model lookups.
    pub fn port_set_live(&mut self, on: bool) {
        self.port_live = on;
        self.port_thread_window_us = if on { PORT_THREAD_WINDOW_US } else { 0 };
        self.port_process_window_us = if on { PORT_PROCESS_WINDOW_US } else { 0 };
        self.port_stage_slice_us = if on { PORT_STAGE_SLICE_US } else { 0 };
        self.port_stage_cap_us = if on { PORT_STAGE_CAP_US } else { 0 };
        self.port_prewarm_us = if on { PORT_PREWARM_SLICE_US } else { 0 };
        self.port_memo.set_enabled(on);
        self.port_memo.set_persistent(on);
        self.port_built_cells.clear();
        self.port_prefetch_resources = !on;
        self.port_stage_reset();
        self.port_vram_swap = false;
        self.port_proxy_swap = false;
        self.port_prewarm_interleave = false;
    }

    /// The time window the thread function compares the timer's time against: the curve at `progress`, lowered by [`Self::port_thread_window_us`]. With the window at 0 this is the unmodified value.
    pub fn thread_time_limit(&self, progress: f32) -> f32 {
        let limit = curve_output(&self.curves[0], progress);
        if self.port_thread_window_us == 0 {
            return limit;
        }
        let win = if self.port_proxy_swap {
            self.port_thread_window_us.max(PORT_PROXY_THREAD_WINDOW_US)
        } else {
            self.port_thread_window_us
        };
        if self.port_proxy_swap { u64::from(win).to_f32_lossy() } else { limit.min(u64::from(win).to_f32_lossy()) }
    }

    /// Exists only in Avenue: the window of this tick for processing loaded cells, in the timer's
    /// µs (0 = the original's stop rule only). During a proxy zoom swap uses
    /// [`PORT_PROXY_PROCESS_WINDOW_US`] so on-screen cells converge quickly while keeping each
    /// frame inside budget.
    pub fn process_window(&self) -> u32 {
        if self.port_proxy_swap && self.port_process_window_us != 0 {
            self.port_process_window_us.max(PORT_PROXY_PROCESS_WINDOW_US)
        } else {
            self.port_process_window_us
        }
    }

    /// Exists only in Avenue: whether the cells on screen are still loading: the spiral has not
    /// left the screen yet ([`PORT_VISIBLE_PROGRESS`]) while there is a task, or the cells it
    /// queued before leaving it are not all built.
    pub fn port_visible_loading(&self) -> bool {
        match self.port_visible_cells {
            None => !self.tasks.is_empty() || !self.loaded_cells.is_empty(),
            // The dry cut's deferred off-screen cells are not on screen (see
            // `port_dry_cut_zoom_commit`).
            Some(n) => self.port_cells_built.saturating_add(self.port_cells_deferred) < n,
        }
    }

    /// Exists only in Avenue: a new spiral (start, refocus, cancel) starts the screen over.
    fn port_reset_visible(&mut self) {
        self.port_cells_queued = 0;
        self.port_cells_built = 0;
        self.port_visible_cells = None;
        // The dry cut's deferred cells belong to the old spiral; the new one queues them again.
        self.port_deferred_offscreen_cells.clear();
        self.port_cells_deferred = 0;
        self.port_deferred_fed = (0, 0);
        // The queued cells went with the old spiral, so nothing of the new one is prepared; the
        // staging's cap keeps running (a refocus is the same load).
        self.port_stage_prepared = 0;
    }

    /// Exists only in Avenue: drops the staging (a new zoom or rotation, a cancel, the city
    /// closing, or a commit). Nothing staged refers to an occupant, so there is nothing else to
    /// release.
    fn port_stage_reset(&mut self) {
        self.port_stage_prepared = 0;
        self.port_stage_started = false;
    }

    /// Exists only in Avenue: the prewarm targets of the current view: every other zoom level,
    /// nearest first (zoom + 1, zoom - 1, zoom + 2, zoom - 2, ...; in before out: zooming in is the
    /// common move), at the current rotation.
    fn port_prewarm_restart(&mut self) {
        self.port_prewarm_spiral = None;
        self.port_prewarm_targets.clear();
        if self.port_prewarm_us == 0 {
            return;
        }
        let n = DIAGONAL_SCREEN_CELLS_PER_PIXEL.len().trunc::<i32>();
        for d in 1..n {
            for z in [self.zoom.wrapping_add(d), self.zoom.wrapping_sub(d)] {
                if (0..n).contains(&z) {
                    self.port_prewarm_targets.push(z);
                }
            }
        }
    }

    /// While the budget is positive and there is room in the cell vector (fewer than the cell cap), the next cell of the spiral iterator enters the vector.
    /// When resource loading is on, that cell's occupants have their resources loaded, and the budget is reduced by the occupant cost, or by the empty-cell cost when there are none.
    /// A finished spiral marks the task finished and posts messages 1 and 3 (preceded by 0 if any cell entered during this call). A full vector or a spent budget posts 0.
    /// The budget ends at -1. Returns whether the vector holds fewer cells than the cap.
    /// This exists only in Avenue (B0444): the room is [`Self::port_cell_cap`], which is the normal cap outside the zoom staging.
    pub fn continue_load_task(&mut self, task: &mut Task, budget: &mut f32) -> bool {
        let full = |l: &Self| (l.loaded_cells.len() as u64) < u64::from(l.port_cell_cap());
        if *budget > 0.0 {
            // v7: a full lap has already gone by.
            let mut any = false;
            loop {
                if self.loaded_cells.len() as u64 >= u64::from(self.port_cell_cap()) {
                    *budget = -1.0;
                    if any {
                        self.add_main_thread_message(0);
                    }
                    return full(self);
                }
                let Some((x, z)) = self.spiral_next() else {
                    task.progress_state = 2;
                    *budget = -1.0;
                    if any {
                        self.add_main_thread_message(0);
                    }
                    self.add_main_thread_message(1);
                    self.add_main_thread_message(3);
                    return full(self);
                };
                // This exists only in Avenue (live play): a cell already built for this zoom and
                // rotation (a pan's new spiral over the previous view) needs nothing.
                if self.port_live && self.port_built_cells.contains(x, z) {
                    continue;
                }
                if self.load_occupants_enabled {
                    let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                    // &l64 in both corners: l64/l60 (x, z) are contiguous, it is the cell (x, z).
                    let cell = [x, z];
                    let om = self.occupant_manager.clone().expect("cSC4ModelBackgroundLoader+0x30");
                    let filter = self.filter_rc();
                    om.get_occupants_by_standard_city_cells_filter(
                        &mut list,
                        Some(&cell),
                        Some(&cell),
                        filter.as_ref(),
                        u32::MAX,
                    );
                    let empty = list.is_empty();
                    if !empty && self.port_prefetch_resources {
                        // This exists only in Avenue (B0444): see `port_prefetch_resources`.
                        for occ in &list {
                            self.load_resources_for_occupant(occ, self.zoom, self.rotation.cast_signed());
                        }
                    }
                    if !empty {
                        self.port_predecode_feed(&list);
                    }
                    if let Some(lists) = self.port_dry_cut_lists.as_mut() {
                        lists.insert((x, z), std::mem::take(&mut list));
                    }
                    let cost = if empty {
                        curve_output(&self.curves[5], task.progress)
                    } else {
                        // The Release (slot 2) of each occupant and the clear of the list.
                        list.clear();
                        curve_output(&self.curves[4], task.progress)
                    };
                    *budget -= cost;
                }
                self.loaded_cells.push(GridPoint { x, y: z });
                self.port_cells_queued += 1;
                if !(*budget > 0.0) {
                    break;
                }
                // This exists only in Avenue (B0444): the window is checked after every cell, not
                // only when the curve budget runs out (ten empty cells per renewal on retail data).
                // Ends the call as a spent budget does. Off (0) in the deterministic mode.
                if self.port_thread_window_us != 0
                    && u64::from(self.timer_48.get_elapsed_time()).to_f32_lossy()
                        >= self.thread_time_limit(task.progress)
                {
                    break;
                }
                any = true;
            }
            *budget = -1.0;
            self.add_main_thread_message(0);
            return full(self);
        }
        *budget = -1.0;
        full(self)
    }

    /// Under the lock and with the timer restarted, the budget starts from the curve at 0.
    /// While there is a task, the last continue has not filled the vector, and loading is not suspended: a spent budget (`<= 0`) is only renewed (curve at the task's progress) if the timer's time is still below the time limit ([`Self::thread_time_limit`]).
    /// A task in state 0 is started (if its phase is 0) and continued. Its progress, `(int)sqrtf((2*ring)^2 - cells) / (size + 1)`, is stored on the task and on the loader's progress field. State 1 zeroes the loader's progress. A finished task (state 2) leaves the list.
    /// At the end, with the simulator paused and the loader's progress above the threshold, it posts 3. Returns 0.
    pub fn thread_function(&mut self) -> i32 {
        self.lock.lock();
        self.timer_48.restart();
        let mut budget = curve_output(&self.curves[6], 0.0);
        let mut go_on = true;
        while !self.tasks.is_empty() {
            if !go_on || self.suspended {
                break;
            }
            let mut t = self.tasks[0];
            if budget <= 0.0 {
                let limit = self.thread_time_limit(t.progress);
                // `movl %eax,%eax; cvtsi2ss %rax`: the unsigned u32.
                let elapsed = u64::from(self.timer_48.get_elapsed_time()).to_f32_lossy();
                if elapsed >= limit {
                    break;
                }
                budget = curve_output(&self.curves[6], t.progress);
            }
            if t.state == 0 {
                if t.progress_state == 0 {
                    self.begin_load_task(&mut t);
                }
                go_on = self.continue_load_task(&mut t, &mut budget);
                let ring = self.ring.wrapping_shl(1);
                // This exists only in Avenue (B0444): the pending cells are counted at most up to
                // the original's limit, the most the original ever holds; only the zoom staging
                // queues more (`port_cell_cap`), and counting those would hold the progress back (or
                // make the root's argument negative) while the whole screen waits for its one
                // commit. Equal to the original's count whenever the vector is within that limit
                // (always, in the deterministic mode).
                let cells = self.loaded_cells.len().min(self.max_loaded_cells as usize).trunc::<i32>();
                let v = cvtt((ring.wrapping_mul(ring).wrapping_sub(cells).to_f32_lossy()).sqrt()).to_f32_lossy();
                let progress = v / self.view_radius_cells.wrapping_add(1).to_f32_lossy();
                t.progress = progress;
                self.progress_bits = progress.to_bits();
                // This exists only in Avenue (B0444): the cells queued while the spiral was on
                // screen.
                if self.port_visible_cells.is_none() && (progress >= PORT_VISIBLE_PROGRESS || t.progress_state == 2) {
                    self.port_visible_cells = Some(self.port_cells_queued);
                }
            } else if t.state == 1 {
                self.progress_bits = 0.0f32.to_bits();
            }
            self.tasks[0] = t;
            if t.progress_state == 2 {
                self.tasks.remove(0);
            }
        }
        if self.simulator_paused && f32::from_bits(self.progress_bits) > self.resume_progress_threshold {
            self.add_main_thread_message(3);
        }
        self.lock.unlock();
        0
    }

    /// The zoom/rotation entry point: passes the mode, the viewport width (read from the renderer, defaulting to 1024x768), and whether view utilities exist to [`Self::start_loading_with`].
    pub fn start_loading_for_zoom_and_rotation(
        &mut self,
        zoom: i32,
        rotation: i32,
        rect: &GridRect<i32>,
        center: &GridPoint<i32>,
    ) {
        let mode = Self::current_tunables_mode();
        let r = ctx().renderer();
        let r = &r;
        let (mut w, mut h) = (1024u32, 768u32);
        r.get_viewport_size(&mut w, &mut h);
        let vu = crate::camera_control::view_utilities().is_some();
        self.start_loading_with(zoom, rotation, rect, center, mode, w, vu);
    }

    /// The body of [`Self::start_loading_for_zoom_and_rotation`] with the mode, viewport width and view-utility presence already read. These are plain getters, so reading them before taking the lock is safe.
    /// A new mode rereads the tunables. The task list, progress, resource set and cell vector are emptied. Zoom and rotation are stored.
    /// The diameter value becomes `(int)((float)width * diagonal cells per pixel for the zoom)`. The filter takes the zoom and rotation.
    /// With view utilities, a new task (rectangle and center) enters at the end and posts 2.
    #[allow(clippy::too_many_arguments)]
    pub fn start_loading_with(
        &mut self,
        zoom: i32,
        rotation: i32,
        rect: &GridRect<i32>,
        center: &GridPoint<i32>,
        mode: i32,
        viewport_width: u32,
        view_utilities: bool,
    ) {
        self.lock.lock();
        if self.tunables_mode != mode.cast_unsigned() {
            self.tunables_mode = mode.cast_unsigned();
            self.read_tunable_values();
        }
        self.tasks.clear();
        self.progress_bits = 0;
        self.clear_resource_set();
        self.loaded_cells.clear();
        self.port_reset_visible();
        // This exists only in Avenue (B0444): a new zoom or rotation drops the staging of the
        // previous one (its prepared resources stay in the memo) and points the prewarm at the new
        // neighbours.
        self.port_stage_reset();
        self.port_vram_swap = false;
        self.port_proxy_swap = false;
        self.port_prewarm_interleave = false;
        self.zoom = zoom;
        self.rotation = rotation.cast_unsigned();
        self.port_built_cells.retarget(zoom, rotation.cast_unsigned());
        self.port_view = (*rect, *center, viewport_width);
        self.port_prewarm_restart();
        self.view_radius_cells = cvtt(u64::from(viewport_width).to_f32_lossy() * diagonal_cells_per_pixel(zoom));
        self.zoom_rotation_filter
            .as_ref()
            .expect("cSC4ModelBackgroundLoader+0x150 (the original does not test)")
            .set_zoom_and_rotation(zoom, rotation);
        if view_utilities {
            self.tasks.push(Task {
                state: 0,
                progress_state: 0,
                progress: 0.0,
                rect: *rect,
                center: *center,
                tail_24: 0,
            });
            self.add_main_thread_message(2);
        }
        self.lock.unlock();
    }

    /// Under the lock, empties the task list, the cell vector and the resource set.
    pub fn cancel_all_load_tasks(&mut self) {
        self.lock.lock();
        self.tasks.clear();
        self.loaded_cells.clear();
        self.clear_resource_set();
        self.port_reset_visible();
        self.port_stage_reset();
        self.port_vram_swap = false;
        self.port_proxy_swap = false;
        self.port_prewarm_interleave = false;
        self.port_prewarm_targets.clear();
        self.port_prewarm_spiral = None;
        self.lock.unlock();
    }

    /// For each cell in the vector, its occupants (matching the filter, with any mask) go to the model maker's occupant-model loading for the zoom and rotation.
    /// After more cells than the cell-limit curve and more time than the time curve (both evaluated at the first task's progress, or at 0 with no task), it stops.
    /// Cells before the current one leave the vector. The current one stays, because its position is recorded before advancing. Returns whether the vector emptied.
    pub fn process_loaded_cells(&mut self) -> bool {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let end = self.loaded_cells.len();
        if end == 0 {
            return true;
        }
        let mut i = 0usize;
        let mut count: u32 = 0;
        // This exists only in Avenue (B0444): this tick's window, fixed at the start (the counters
        // move below), and `AddModel`'s memo on while the models are built.
        let window = self.process_window();
        let _building = MemoBuilding::new(&self.port_memo);
        loop {
            let cell = [self.loaded_cells[i].x, self.loaded_cells[i].y];
            let om = self.occupant_manager.clone().expect("cSC4ModelBackgroundLoader+0x30");
            let filter = self.filter_rc();
            let perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::OmQuery);
            let cached = self.port_dry_cut_lists.as_mut().and_then(|l| l.remove(&(cell[0], cell[1])));
            match cached {
                Some(found) => list.extend(
                    found.into_iter().filter(|o| filter.as_ref().is_none_or(|f| f.is_occupant_included(Some(o)))),
                ),
                None => {
                    om.get_occupants_by_standard_city_cells_filter(
                        &mut list,
                        Some(&cell),
                        Some(&cell),
                        filter.as_ref(),
                        u32::MAX,
                    );
                }
            }
            drop(perf);
            if !list.is_empty() {
                let mm = self.model_maker.clone().expect("cSC4ModelBackgroundLoader+0x20");
                // This exists only in Avenue, live play: the renderer counts these swaps for this
                // zoom's retained scene slot alone, not as city changes
                // (`Render3D::port_zoom_model_swap`).
                // Once the visible screen is already committed (`!port_committing &&
                // !port_visible_loading()`), the remaining deferred/tail cells are off-screen and
                // must not dirty the Classic slot that was just captured.
                let offscreen_tail = !self.port_vram_swap && !self.port_committing && !self.port_visible_loading();
                let _swap = if self.port_live {
                    crate::render_3d::port_live_render().map(|r| {
                        let rot = self.rotation.cast_signed();
                        if offscreen_tail {
                            r.port_zoom_model_swap_offscreen(self.zoom, rot)
                        } else {
                            r.port_zoom_model_swap(self.zoom, rot)
                        }
                    })
                } else {
                    None
                };
                for occ in &list {
                    mm.load_occupant_models_for_zoom_and_rotation(occ, self.zoom, self.rotation.cast_signed());
                }
                // The Release (slot 2) of each occupant and the clear of the list.
                list.clear();
            }
            let x = if self.tasks.is_empty() { 0.0 } else { self.tasks[0].progress };
            let max_time = curve_output(&self.curves[2], x);
            let max_cells = curve_output(&self.curves[3], x);
            count = count.wrapping_add(1);
            // This exists only in Avenue (B0444): the staging's commit builds every staged cell in
            // this one call (the screen's swaps land in one frame); see `port_stage_commit`.
            let commit = self.port_committing;
            if !commit && count.to_f32_lossy() > max_cells && self.timer_60.get_elapsed_time().to_f32_lossy() > max_time
            {
                break;
            }
            // This exists only in Avenue (B0444): the tick's model-building window (see
            // `PORT_PROCESS_WINDOW_US`), checked after every cell; at least one cell is done per
            // call, so the load always moves on.
            if !commit && window != 0 && self.timer_60.get_elapsed_time() > window {
                break;
            }
            i += 1;
            if i == end {
                break;
            }
        }
        // The current cell (`i`) stays queued, so the cells built are the ones drained.
        if self.port_live {
            for c in &self.loaded_cells[..i] {
                self.port_built_cells.insert(c.x, c.y);
            }
        }
        self.port_cells_built += i as u64;
        self.loaded_cells.drain(..i);
        self.loaded_cells.is_empty()
    }

    /// Runs the thread function. Without pending messages it returns that result.
    /// Otherwise, under the lock with the message timer restarted, each message is handled in order: 0 = process loaded cells (if any; if not finished, stop and leave the messages queued), 1 = load-for-zoom completed with the zoom, 2/3 = hidden pause/resume of the simulator with the flag.
    /// When all are processed, the vector empties and the pending count resets to 0. Returns the unlock's result.
    /// This exists only in Avenue, and only in live play (the constructor and the deterministic mode run exactly one tick here):
    /// - a tick right after a frame the camera panned on ([`crate::render_3d::port_take_pan_frame`]) does nothing, so pan frames keep their time;
    /// - while cells on screen are loading, the tick stages them ([`Self::port_stage_tick`]): no occupant changes until the whole screen is committed at once;
    /// - otherwise one tick within [`PORT_PAN_FRAME_BUDGET_US`], or, with nothing to load, the idle prewarm of the next zoom levels ([`Self::port_prewarm_tick`]).
    pub fn process_background_thread_to_main_thread_communications(&mut self) -> i32 {
        // This exists only in Avenue: the pre-decode worker's finished entries move to its ready
        // set (no wait).
        if let Some(p) = self.port_predecode.as_mut() {
            p.poll();
        }
        if !self.port_live {
            return self.process_communications_once();
        }
        if crate::render_3d::port_take_pan_frame() {
            return 0;
        }
        if self.port_stage_slice_us != 0 && !self.port_vram_swap && self.port_visible_loading() {
            return self.port_stage_tick();
        }
        if self.port_proxy_swap {
            return self.port_proxy_swap_tick();
        }
        self.port_feed_deferred_cells();
        if self.tasks.is_empty() && self.loaded_cells.is_empty() && !self.has_messages {
            self.port_end_vram_swap();
            self.port_prewarm_tick();
            return 0;
        }
        // This exists only in Avenue, live play: once the current zoom's visible screen is already
        // loaded and only far off-screen cells remain, interleave adjacent-zoom prewarming on
        // alternate ticks (each tick stays inside <= 2.5 ms) so models and FSH textures for zoom±1
        // warm up before the user zooms instead of starving until the entire city finishes.
        if !self.port_vram_swap
            && !self.port_visible_loading()
            && self.port_prewarm_us != 0
            && !self.port_prewarm_targets.is_empty()
        {
            self.port_prewarm_interleave = !self.port_prewarm_interleave;
            if self.port_prewarm_interleave {
                self.port_prewarm_tick();
                return 0;
            }
        }
        self.process_communications_once()
    }

    /// This exists only in Avenue, live play: one non-blocking tick while a resident neighbour VRAM
    /// slot is replayed as an instant proxy ([`Self::port_proxy_swap`]). Queues spiral cells until
    /// the screen is covered, defers off-screen cells so the budget builds only on-screen cells,
    /// and ends the proxy swap once every on-screen cell has swapped so the next frame captures the
    /// crisp native `(zoom, rotation)` slot.
    pub fn port_proxy_swap_tick(&mut self) -> i32 {
        match PortScreenTest::new() {
            Some(t) => self.port_proxy_swap_tick_with(|_, c| t.on_screen(c)),
            None => self.port_proxy_swap_tick_with(|_, _| true),
        }
    }

    /// [`Self::port_proxy_swap_tick`] with the on-screen predicate injected (tests).
    pub fn port_proxy_swap_tick_with(&mut self, on_screen: impl Fn(&Self, GridPoint<i32>) -> bool) -> i32 {
        let mut r = 0;
        self.port_dry_cut_lists = Some(std::collections::HashMap::new());
        if self.port_visible_cells.is_none() {
            let spiral_cap = if self.port_thread_window_us == 0 {
                PORT_PROXY_THREAD_WINDOW_US
            } else {
                self.port_thread_window_us.max(PORT_PROXY_THREAD_WINDOW_US)
            };
            self.port_pass_timer.restart();
            while self.port_visible_cells.is_none()
                && !self.tasks.is_empty()
                && (self.loaded_cells.len() as u64) < u64::from(self.port_cell_cap())
                && self.port_pass_timer.get_elapsed_time() < spiral_cap
            {
                let before = self.port_progress_mark();
                r = self.thread_function();
                if self.port_progress_mark() == before {
                    break;
                }
            }
            if !self.loaded_cells.is_empty() {
                self.port_defer_offscreen_cells(on_screen);
            }
        }
        if !self.loaded_cells.is_empty() && !self.main_thread_messages.contains(&0) {
            self.add_main_thread_message(0);
        }
        if self.has_messages {
            r = self.process_main_thread_messages();
        }
        self.port_dry_cut_lists = None;
        if self.loaded_cells.is_empty() && !self.port_visible_loading() {
            self.port_end_proxy_swap();
        }
        r
    }

    /// This exists only in Avenue, live play: every visible cell of a proxy-backed zoom
    /// ([`Self::port_proxy_swap`]) has swapped into the quad grid: leave proxy mode and trigger a
    /// full view update so the next frame captures the crisp native `(zoom, rotation)` slot.
    fn port_end_proxy_swap(&mut self) {
        if !std::mem::take(&mut self.port_proxy_swap) {
            return;
        }
        self.port_vram_swap = false;
        let stats = crate::render_3d::port_live_render().map(|r| {
            r.port_end_proxy_zoom_swap(self.zoom, self.rotation.cast_signed());
            r.port_take_swap_stats()
        });
        if framework::perf::enabled() {
            let st = stats.unwrap_or_default();
            eprintln!(
                "avenue: zoom-proxy done z={} rot={} partial_updates={} dirty_rects={} terrain_suppressed={}",
                self.zoom, self.rotation, st.partial_updates, st.dirty_rects, st.terrain_suppressed
            );
        }
    }

    /// This exists only in Avenue, live play: the background swap of a resident zoom
    /// ([`Self::port_vram_swap`]) has built the screen: the renderer may capture that zoom again.
    fn port_end_vram_swap(&mut self) {
        if !std::mem::take(&mut self.port_vram_swap) {
            return;
        }
        let stats = crate::render_3d::port_live_render().map(|r| {
            r.port_end_zoom_swap(self.zoom, self.rotation.cast_signed());
            r.port_take_swap_stats()
        });
        if framework::perf::enabled() {
            // `partial_updates` / `dirty_rects`: what reached the screen during the swap (0 for a
            // clean one, tools/e2e_perf_gate.py); `terrain_suppressed`: the `TerrainRedisplayed`
            // rectangles dropped (`Render3D::port_terrain_redisplay_suppressed`).
            let st = stats.unwrap_or_default();
            eprintln!(
                "avenue: zoom-swap done z={} rot={} (vram scene kept) partial_updates={} dirty_rects={} terrain_suppressed={}",
                self.zoom, self.rotation, st.partial_updates, st.dirty_rects, st.terrain_suppressed
            );
        }
    }

    /// This exists only in Avenue (B0444): what a run of the tick moves (cells queued and built,
    /// tasks and messages left); equal before and after a run = nothing more to gain in this tick.
    fn port_progress_mark(&self) -> (u64, u64, usize, usize, usize) {
        (
            self.port_cells_queued,
            self.port_cells_built,
            self.tasks.len(),
            self.loaded_cells.len(),
            self.main_thread_messages.len(),
        )
    }

    /// A single pass of the communications handling described on [`Self::process_background_thread_to_main_thread_communications`].
    fn process_communications_once(&mut self) -> i32 {
        let r = self.thread_function();
        if !self.has_messages {
            return r;
        }
        self.process_main_thread_messages()
    }

    /// The message half of the communications processing, run after the thread function.
    fn process_main_thread_messages(&mut self) -> i32 {
        self.lock.lock();
        self.timer_60.restart();
        let msgs = self.main_thread_messages.clone();
        let mut stop = false;
        for m in msgs {
            match m {
                0 => {
                    if !self.loaded_cells.is_empty() {
                        stop = !self.process_loaded_cells();
                    }
                }
                1 => self
                    .model_maker
                    .clone()
                    .expect("cSC4ModelBackgroundLoader+0x20")
                    .load_for_zoom_level_completed(self.zoom),
                2 => self.port_hidden_pause(),
                3 if self.simulator_paused => {
                    if let Some(s) = &self.simulator {
                        s.hidden_resume();
                    }
                    self.simulator_paused = false;
                }
                _ => {}
            }
            if stop {
                break;
            }
        }
        if !stop {
            self.main_thread_messages.clear();
            self.has_messages = false;
        }
        self.lock.unlock().cast_signed()
    }

    /// Message 2: pauses the simulator once (hidden pause) with the flag set.
    fn port_hidden_pause(&mut self) {
        if !self.simulator_paused {
            if let Some(s) = &self.simulator {
                s.hidden_pause();
            }
            self.simulator_paused = true;
        }
    }

    /// This exists only in Avenue (B0444): delivers the hidden pause (message 2) that starting the
    /// load for a zoom and rotation posts at the front of the queue right away, as the original's
    /// first tick does, while the staging holds the cell messages back.
    fn port_deliver_leading_pause(&mut self) {
        while self.main_thread_messages.first() == Some(&2) {
            self.main_thread_messages.remove(0);
            self.port_hidden_pause();
        }
        if self.main_thread_messages.is_empty() {
            self.has_messages = false;
        }
    }

    /// This exists only in Avenue (B0444): one live tick of the zoom staging (see
    /// [`PORT_STAGE_SLICE_US`]). Within the slice, checked after every cell: the thread function
    /// queues the spiral's next cells and each queued cell is prepared ([`Self::port_prepare_cell`]:
    /// its occupants' model resources into the memo); no loaded-cell processing runs, so no
    /// occupant's models change and the screen keeps the previous scene. The staging is ready once
    /// every queued cell is prepared and the spiral has left the screen (or finished, or filled the
    /// cell vector `loaded_cells`); then, or past [`Self::port_stage_cap_us`] since the load started,
    /// [`Self::port_stage_commit`] swaps them all in this tick.
    pub fn port_stage_tick(&mut self) -> i32 {
        if !self.port_stage_started {
            self.port_stage_started = true;
            self.port_stage_timer.restart();
        }
        self.port_pass_timer.restart();
        let base = self.port_stage_slice_us;
        self.port_pass_slice_us = base;
        let mark = self.port_memo.warmth_mark();
        let slice = |l: &Self| l.port_stage_limit_us(base, mark);
        self.port_deliver_leading_pause();
        loop {
            while self.port_stage_prepared < self.loaded_cells.len() {
                if self.port_pass_timer.get_elapsed_time() >= slice(self) {
                    break;
                }
                let cell = self.loaded_cells[self.port_stage_prepared];
                self.port_prepare_cell(cell);
                self.port_stage_prepared += 1;
            }
            if self.port_stage_ready() || self.port_pass_timer.get_elapsed_time() >= slice(self) {
                break;
            }
            let before = self.port_progress_mark();
            self.thread_function();
            self.port_deliver_leading_pause();
            if self.port_progress_mark() == before {
                // Suspended (a scroll) or nothing left to queue: wait for the next tick.
                break;
            }
        }
        self.port_pass_slice_us = 0;
        if self.port_stage_ready() || self.port_stage_timer.get_elapsed_time() >= self.port_stage_cap_us {
            return self.port_stage_commit();
        }
        0
    }

    /// This exists only in Avenue (B0444): the time a staging tick may run, given the memo's
    /// [`PortResourceMemo::warmth_mark`] at the tick's start: [`PORT_STAGE_WARM_SLICE_US`] while
    /// everything the tick prepared was a memo hit (at least one hit, no model loaded, no texture
    /// warmed), so a warm screen commits in the tick the zoom started; `base` as soon as anything
    /// was cold, or with nothing prepared yet.
    pub fn port_stage_limit_us(&self, base: u32, mark: (usize, usize, u64)) -> u32 {
        let (len, tex, hits) = self.port_memo.warmth_mark();
        if base != 0 && (len, tex) == (mark.0, mark.1) && hits > mark.2 {
            base.max(PORT_STAGE_WARM_SLICE_US)
        } else {
            base
        }
    }

    /// This exists only in Avenue (B0444): every queued cell is prepared and the spiral has queued
    /// the whole screen (or ended, or filled the staging's [`PORT_STAGE_MAX_CELLS`]: only then is
    /// the screen committed in more than one batch).
    pub fn port_stage_ready(&self) -> bool {
        self.port_stage_prepared >= self.loaded_cells.len() && self.port_stage_screen_queued()
    }

    /// This exists only in Avenue (B0444): the spiral has queued the whole screen (or ended, or
    /// filled the staging's [`PORT_STAGE_MAX_CELLS`]).
    pub fn port_stage_screen_queued(&self) -> bool {
        self.port_visible_cells.is_some()
            || self.tasks.is_empty()
            || self.loaded_cells.len() as u64 >= u64::from(self.port_cell_cap())
    }

    /// This exists only in Avenue: the room in the cell vector checked when loading. This is the cell cap, raised to [`PORT_STAGE_MAX_CELLS`] while live zoom staging is queueing the screen (the spiral has not left it yet), so the whole screen is staged
    /// and committed once.
    /// Outside live play (the deterministic mode) it is always the cap.
    pub fn port_cell_cap(&self) -> u32 {
        if self.port_stage_slice_us != 0
            && (!self.port_vram_swap || self.port_proxy_swap)
            && self.port_visible_cells.is_none()
        {
            self.max_loaded_cells.max(PORT_STAGE_MAX_CELLS)
        } else {
            self.max_loaded_cells
        }
    }

    /// This exists only in Avenue (B0444): the staging's commit: the queued messages in the
    /// original's order (processing the loaded cells of every staged cell, then load-for-zoom
    /// completed and the hidden resume if the spiral ended), with no window, so every on-screen swap
    /// lands before the next frame; their models come from the memo the staging filled. The
    /// occupants are asked again here, so one removed meanwhile is simply not there. A commit that
    /// built cells tells the renderer ([`crate::render_3d::port_note_zoom_load_batch`]), which
    /// redraws the view once.
    pub fn port_stage_commit(&mut self) -> i32 {
        let log = framework::perf::enabled();
        let t0 = log.then(std::time::Instant::now);
        let staged_cells = self.loaded_cells.len();
        let built = self.port_cells_built;
        let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Commit);
        self.port_committing = true;
        let r = if self.has_messages { self.process_main_thread_messages() } else { 0 };
        self.port_committing = false;
        self.port_stage_reset();
        if self.port_cells_built != built {
            crate::render_3d::port_note_zoom_load_batch();
        }
        if let Some(t0) = t0 {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            if ms >= 10.0 {
                let (memo_len, tex_len, hits) = self.port_memo.warmth_mark();
                let (occ_hits, sh_hits, parked) = self.model_maker.as_ref().map_or((0, 0, 0), |mm| {
                    let c = mm.port_occupant_cache.borrow();
                    (c.model_hits, c.shadow_hits, c.parked_len())
                });
                eprintln!(
                    "avenue: zoom-commit z={} rot={} cells={} offscreen={} built={} time={ms:.1} ms (memo={memo_len} tex={tex_len} hits={hits} occ_hits={occ_hits} sh_hits={sh_hits} parked={parked})",
                    self.zoom,
                    self.rotation,
                    staged_cells,
                    self.port_deferred_offscreen_cells.len(),
                    self.port_cells_built - built
                );
            }
        }
        r
    }

    /// Only in Avenue, during live play: the zoom's dry cut, called right after start-loading in the zoom
    /// change ([`crate::model_maker::ModelMaker::do_zoom_and_rotation_change`]), inside the
    /// post-view-zoom step.
    /// The spiral queues the screen ([`PORT_VISIBLE_PROGRESS`], or until it ends). The queued cells off
    /// screen ([`Self::port_cell_on_screen`]) move to [`Self::port_deferred_offscreen_cells`], and the rest
    /// are prepared and committed at once ([`Self::port_stage_commit`]), so the first frame at the new zoom
    /// already shows the new models.
    /// Past [`PORT_DRY_CUT_CAP_US`] it stops and the staging ticks ([`Self::port_stage_tick`]) finish the
    /// screen. Returns the commit's result (0 without one). Off outside live play and without a staging,
    /// where the normal ticks run.
    /// Measured with `AVENUE_FRAME_LOG=1` (128x128 city, 1600x1200 Retina 2x): the square spiral up to
    /// [`PORT_VISIBLE_PROGRESS`] holds 4-6x more cells than the viewport shows (6562 at zoom 3, 13227 at
    /// zoom 2: 175-240 ms commits). A staging over its warm slice left the first two frames drawing the
    /// old zoom's models (140 ms each) with visible texture pops.
    /// When the renderer still holds a clean retained scene of the new zoom covering the view
    /// ([`crate::render_3d::Render3D::port_has_cached_zoom_scene`]), there is no commit at all: the
    /// first frame replays that scene from VRAM, and the grid's swaps run in the background ticks
    /// ([`Self::port_vram_swap`]) without touching the screen.
    pub fn port_dry_cut_zoom_commit(&mut self) -> i32 {
        if !self.port_live || self.port_stage_slice_us == 0 || !self.port_visible_loading() {
            return 0;
        }
        let rot = self.rotation.cast_signed();
        if let Some(r) = crate::render_3d::port_live_render() {
            if r.port_has_cached_zoom_scene(self.zoom, rot) {
                r.port_begin_zoom_swap(self.zoom, rot);
                self.port_vram_swap = true;
                self.port_proxy_swap = false;
                if framework::perf::enabled() {
                    eprintln!(
                        "avenue: zoom-commit skipped z={} rot={} (vram scene resident)",
                        self.zoom, self.rotation
                    );
                }
                return 0;
            }
            if let Some(proxy_key) = r.port_find_proxy_zoom_scene(self.zoom, rot) {
                r.port_begin_proxy_zoom_swap(self.zoom, rot, proxy_key);
                self.port_vram_swap = true;
                self.port_proxy_swap = true;
                if framework::perf::enabled() {
                    eprintln!(
                        "avenue: zoom-commit z={} rot={} cells=0 offscreen=0 built=0 time=0.0 ms (proxy={proxy_key:#x})",
                        self.zoom, self.rotation
                    );
                }
                return 0;
            }
        }
        // The view utilities, terrain and viewport are looked up once for every queued cell.
        match PortScreenTest::new() {
            Some(t) => self.port_dry_cut_zoom_commit_with(PORT_DRY_CUT_CAP_US, |_, c| t.on_screen(c)),
            None => self.port_dry_cut_zoom_commit_with(PORT_DRY_CUT_CAP_US, |_, _| true),
        }
    }

    /// [`Self::port_dry_cut_zoom_commit`] with its cap and on-screen test given (the tests).
    pub fn port_dry_cut_zoom_commit_with(
        &mut self,
        cap_us: u32,
        on_screen: impl Fn(&Self, GridPoint<i32>) -> bool,
    ) -> i32 {
        if !self.port_stage_started {
            self.port_stage_started = true;
            self.port_stage_timer.restart();
        }
        self.port_pass_timer.restart();
        self.port_pass_slice_us = cap_us;
        self.port_deliver_leading_pause();
        self.port_dry_cut_lists = Some(std::collections::HashMap::new());
        let r = self.port_dry_cut_inner(cap_us, on_screen);
        self.port_dry_cut_lists = None;
        r
    }

    /// The body of [`Self::port_dry_cut_zoom_commit_with`] after its setup.
    fn port_dry_cut_inner(&mut self, cap_us: u32, on_screen: impl Fn(&Self, GridPoint<i32>) -> bool) -> i32 {
        // The screen into `loaded_cells`: the spiral until it leaves the screen, ends, fills the
        // staging, stalls (suspended) or the cap is reached.
        let perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Spiral);
        while self.port_visible_cells.is_none()
            && !self.tasks.is_empty()
            && (self.loaded_cells.len() as u64) < u64::from(self.port_cell_cap())
            && self.port_pass_timer.get_elapsed_time() < cap_us
        {
            let before = self.port_progress_mark();
            self.thread_function();
            self.port_deliver_leading_pause();
            if self.port_progress_mark() == before {
                break;
            }
        }
        drop(perf);
        let perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Defer);
        self.port_defer_offscreen_cells(on_screen);
        drop(perf);
        if self.port_stage_screen_queued() {
            // The commit right below builds these very cells with the memo building
            // (`ProcessLoadedCells`' `MemoBuilding`), loading each model and texture as it goes; a
            // preparation pass first would only walk the same occupants twice in this call.
            self.port_stage_prepared = self.loaded_cells.len();
        } else {
            // Past the cap: the staging ticks commit later, so the queued cells are prepared now.
            let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Prepare);
            while self.port_stage_prepared < self.loaded_cells.len() && self.port_pass_timer.get_elapsed_time() < cap_us
            {
                let cell = self.loaded_cells[self.port_stage_prepared];
                self.port_prepare_cell(cell);
                self.port_stage_prepared += 1;
            }
        }
        self.port_pass_slice_us = 0;
        if self.port_stage_ready() {
            return self.port_stage_commit();
        }
        0
    }

    /// Only in Avenue (live play): moves the queued cells (`loaded_cells`) not yet prepared that
    /// `on_screen` rejects to the back of [`Self::port_deferred_offscreen_cells`], keeping the
    /// spiral's order on both sides; [`Self::port_cells_deferred`] counts them. Returns how many
    /// moved.
    pub fn port_defer_offscreen_cells(&mut self, on_screen: impl Fn(&Self, GridPoint<i32>) -> bool) -> usize {
        let start = self.port_stage_prepared.min(self.loaded_cells.len());
        let tail: Vec<GridPoint<i32>> = self.loaded_cells.drain(start..).collect();
        let mut moved = 0usize;
        for c in tail {
            if on_screen(self, c) {
                self.loaded_cells.push(c);
            } else {
                self.port_deferred_offscreen_cells.push_back(c);
                moved += 1;
            }
        }
        self.port_cells_deferred += moved as u64;
        moved
    }

    /// Only in Avenue (live play): keeps up to [`PORT_DEFERRED_FEED_CELLS`] deferred cells at the
    /// front of the queue `loaded_cells`, taken from the front of
    /// [`Self::port_deferred_offscreen_cells`] (nearer than any cell the spiral queues, so they go
    /// before the spiral's backlog), and posts message 0, so the cell builder builds them within
    /// the tick's window ([`PORT_PAN_FRAME_BUDGET_US`]). Nothing while the screen is still loading.
    /// Their changes are off screen, so they cost no redraw
    /// ([`crate::render_3d::Render3D::port_note_model_change`]).
    pub fn port_feed_deferred_cells(&mut self) -> usize {
        if self.port_deferred_offscreen_cells.is_empty() || self.port_visible_loading() {
            return 0;
        }
        // The cell builder drains `loaded_cells` from the front, so the cells built since the last
        // feed were fed ones first.
        let built = usize::try_from(self.port_cells_built.wrapping_sub(self.port_deferred_fed.1)).unwrap_or(usize::MAX);
        let pending = self.port_deferred_fed.0.saturating_sub(built).min(self.loaded_cells.len());
        let room = PORT_DEFERRED_FEED_CELLS.saturating_sub(pending);
        let n = room.min(self.port_deferred_offscreen_cells.len());
        self.port_deferred_fed = (pending + n, self.port_cells_built);
        if n == 0 {
            return 0;
        }
        let batch: Vec<GridPoint<i32>> = self.port_deferred_offscreen_cells.drain(..n).collect();
        self.loaded_cells.splice(pending..pending, batch);
        if !self.main_thread_messages.contains(&0) {
            self.add_main_thread_message(0);
        }
        n
    }

    /// Only in Avenue (live play): whether `cell` (standard city cell, x and z) can draw into the viewport.
    /// Its world box is widened by two cells on x and z and spans the terrain altitude at its centre, from
    /// -64 m to +384 m, so a tall building or an overhang at the screen's edge counts. The box is projected
    /// to the viewport rectangle and tested the way dirty-rectangle insertion tests a rectangle.
    /// Without view utilities, a terrain, or a viewport, the cell counts as on screen.
    pub fn port_cell_on_screen(&self, cell: GridPoint<i32>) -> bool {
        PortScreenTest::new().is_none_or(|t| t.on_screen(cell))
    }

    /// Only in Avenue (B0444): stages one queued cell: its occupants that still need models for the
    /// load's zoom and rotation (the filter `zoom_rotation_filter`) get their model resources into
    /// the memo ([`Self::port_prewarm_occupant`]). Read-only for the occupants.
    fn port_prepare_cell(&mut self, cell: GridPoint<i32>) {
        let filter = self.filter_rc();
        let (zoom, rotation) = (self.zoom, self.rotation.cast_signed());
        self.port_warm_cell(cell, filter.as_ref(), zoom, rotation);
    }

    /// Only in Avenue (B0444): the occupants of `cell` through `filter` get their model resources
    /// for `zoom`/`rotation` into the memo.
    fn port_warm_cell(
        &self,
        cell: GridPoint<i32>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        zoom: i32,
        rotation: i32,
    ) {
        let Some(om) = self.occupant_manager.clone() else { return };
        let c = [cell.x, cell.y];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&c), Some(&c), filter, u32::MAX);
        for occ in &list {
            self.port_prewarm_occupant(occ, zoom, rotation);
        }
    }

    /// Only in Avenue: loads the 3D model resources (type 0x5ad0e817, the only ones `AddModel` reads through
    /// the memo) of `occ` at `zoom`/`rotation` into the memo, using the model ids that resource loading
    /// computes.
    /// Only reads: the occupant, its placeable and its models are left as they are. Returns the keys loaded.
    pub fn port_prewarm_occupant(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32) -> u32 {
        if !self.port_memo.enabled() {
            return 0;
        }
        let mut n = 0;
        for key in Self::port_occupant_s3d_keys(occ, zoom, rotation) {
            let loaded = self.port_memo.prewarm(&key, || {
                let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
                rm.get_resource(&key, ::av_scene3d::res_model::IID_IS3D_RES_MODEL)?.role::<dyn ResModelInterface>()
            });
            n += u32::from(loaded);
            if let Some(model) = self.port_memo.model(&key) {
                self.port_prewarm_model_textures(&model);
            }
        }
        n
    }

    /// Only in Avenue: the 3D model keys [`Self::port_prewarm_occupant`] warms for `occ` at `zoom`/`rotation`.
    /// These are the ids used by resource loading, at the model maker's HD LOD zoom. Empty when the placeable
    /// already has models for both, or the ids are not 3D.
    fn port_occupant_s3d_keys(occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32) -> Vec<PersistResourceKey> {
        if let Some(p) = occ.get_placeable_object() {
            let z = p.get_zoom_levels_created_for().cast_unsigned();
            let r = p.get_rotations_created_for().cast_unsigned();
            if (z >> (zoom.cast_unsigned() & 31)) & 1 != 0 && (r >> (rotation.cast_unsigned() & 31)) & 1 != 0 {
                return Vec::new();
            }
        }
        let mut ids: Vec<u32> = vec![0; 4];
        let mut type_id: u32 = 0x5ad0_e817;
        let mut group_id: u32 = 0xbadb_57f1;
        let mut orientation: u32 = 0;
        let mut state: i32 = 0;
        crate::model_maker_utils::get_occupant_orientation_and_state(&**occ, &mut orientation, &mut state);
        // Only in Avenue, for Retina HiDPI LOD: warm the ids the model maker will ask for at
        // `zoom`.
        crate::model_maker_utils::get_all_model_instance_ids(
            &mut ids,
            None,
            occ,
            crate::model_maker::port_model_zoom(&**occ, zoom),
            rotation,
            state,
            false,
            orientation,
            &mut type_id,
            &mut group_id,
        );
        if type_id != ::av_scene3d::res_model::TYPE_S3D {
            return Vec::new();
        }
        ids.into_iter()
            .filter(|&inst| inst != 0)
            .map(|instance_id| PersistResourceKey { type_id, group_id, instance_id })
            .collect()
    }

    /// Only in Avenue: warms the FSH textures that `model`'s first frame fetch will bind, placing them in the
    /// texture factory's free pool ([`::av_scene3d::res_model::ResModel::port_prewarm_textures`]). The commit
    /// that swaps the models then binds them from the key map, instead of reading, decoding and uploading each
    /// FSH inside the swap's frame (measured: 55% of a commit tick).
    /// Each texture is warmed once per memo lifetime ([`PortResourceMemo`]'s seen set), and checked against the
    /// running pass's slice ([`Self::port_pass_slice_us`]) before each texture. Returns the textures warmed.
    /// Nothing happens without the factory (constructor, deterministic mode) or with the memo off.
    pub fn port_prewarm_model_textures(&self, model: &Rc<dyn ResModelInterface>) -> u32 {
        let Some(f) = self.port_texture_factory.as_ref() else { return 0 };
        if !self.port_memo.enabled() {
            return 0;
        }
        let slice = self.port_pass_slice_us;
        let timer = &self.port_pass_timer;
        let mut more = || slice == 0 || timer.get_elapsed_time() < slice;
        self.port_memo.with_textures_seen(|seen| {
            ::av_scene3d::res_com::port_prewarm_model_textures(model, &f.factory, seen, &mut more)
        })
    }

    /// Only in Avenue (B0444): one idle live tick of the prewarm (see [`PORT_PREWARM_SLICE_US`]):
    /// the spiral around the view's center for the front target zoom, up to the ring where the
    /// screen at that zoom ends ([`PORT_VISIBLE_PROGRESS`]), checked after every cell; a finished
    /// target leaves the list. Only runs with nothing to load, never touches an occupant's models,
    /// and fills only the memo, so the next zoom in or out is a memo hit.
    pub fn port_prewarm_tick(&mut self) {
        if self.port_prewarm_us == 0 || self.port_prewarm_targets.is_empty() || self.occupant_manager.is_none() {
            return;
        }
        self.port_pass_timer.restart();
        self.port_pass_slice_us = self.port_prewarm_us;
        self.port_prewarm_pass();
        self.port_pass_slice_us = 0;
    }

    /// The cells of one [`Self::port_prewarm_tick`], within its slice.
    fn port_prewarm_pass(&mut self) {
        let rotation = self.rotation.cast_signed();
        while let Some(&zoom) = self.port_prewarm_targets.first() {
            if self.port_pass_timer.get_elapsed_time() >= self.port_prewarm_us {
                return;
            }
            // The memo is nearly full: the zooms still queued are the far ones; stop here rather
            // than make the memo start over and lose the near ones.
            if self.port_memo.len() >= PORT_PREWARM_MEMO_HEADROOM {
                self.port_prewarm_targets.clear();
                self.port_prewarm_spiral = None;
                return;
            }
            let (mut it, last_ring) = if let Some(s) = self.port_prewarm_spiral {
                s
            } else {
                let (rect, center, width) = self.port_view;
                let radius = cvtt(u64::from(width).to_f32_lossy() * diagonal_cells_per_pixel(zoom.wrap::<i32>()));
                let last =
                    (PORT_VISIBLE_PROGRESS * radius.wrapping_add(1).to_f32_lossy() * 0.5).ceil().trunc_sat::<i32>();
                let f = self
                    .port_prewarm_filter
                    .get_or_insert_with(crate::model_maker_utils::ZoomRotationModelChangeOccupantFilter::new);
                f.set_zoom_and_rotation(zoom, rotation);
                let it = Self::new_spiral(rect, center, self.direction);
                // The look-ahead restarts with the target, on a copy of the same spiral.
                self.port_predecode_ahead = self.port_predecode.is_some().then_some((it, last, zoom, 0));
                (it, last)
            };
            let (mut x, mut z) = (0i32, 0i32);
            if !it.get_next(&mut x, &mut z) || it.ring_counter > last_ring {
                self.port_prewarm_targets.remove(0);
                self.port_prewarm_spiral = None;
                continue;
            }
            self.port_prewarm_spiral = Some((it, last_ring));
            let filter = self.port_prewarm_filter.clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
            self.port_predecode_ahead_tick(filter.as_ref(), rotation);
            self.port_warm_cell(GridPoint { x, y: z }, filter.as_ref(), zoom, rotation);
            self.port_prewarm_cells += 1;
            if let Some(a) = self.port_predecode_ahead.as_mut() {
                a.3 = a.3.saturating_sub(1);
            }
        }
    }

    /// Only in Avenue (live play, with the pre-decode worker): keeps the look-ahead spiral up to
    /// [`PORT_PREDECODE_AHEAD_CELLS`] cells in front of the prewarm and queues the 3D keys of its
    /// cells' occupants the memo does not hold yet on the worker ([`PortPredecodeSource::Lookup`]),
    /// at most [`PORT_PREDECODE_IN_FLIGHT`] unanswered. The worker reads and QFS-decompresses those
    /// records into the shared decoded cache off the game thread, so when the prewarm reaches the
    /// cell its `GetResource` reads are cache copies instead of decompressions. Answers are only
    /// drained (their bytes are already in the shared cache). Never touches an occupant or the
    /// memo.
    ///
    /// [`PortPredecodeSource::Lookup`]: port_predecode::PortPredecodeSource::Lookup
    fn port_predecode_ahead_tick(&mut self, filter: Option<&Rc<dyn OccupantFilterInterface>>, rotation: i32) {
        let Some(p) = self.port_predecode.as_mut() else { return };
        p.poll();
        self.port_predecode_sent.retain(|&k| p.take(k).is_none());
        if !self.port_memo.enabled() {
            return;
        }
        let Some(om) = self.occupant_manager.clone() else { return };
        while let Some((mut it, last, zoom, lead)) = self.port_predecode_ahead {
            if lead >= PORT_PREDECODE_AHEAD_CELLS || self.port_predecode_sent.len() >= PORT_PREDECODE_IN_FLIGHT {
                return;
            }
            let (mut x, mut z) = (0i32, 0i32);
            if !it.get_next(&mut x, &mut z) || it.ring_counter > last {
                self.port_predecode_ahead = None;
                return;
            }
            self.port_predecode_ahead = Some((it, last, zoom, lead + 1));
            let c = [x, z];
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&c), Some(&c), filter, u32::MAX);
            for occ in &list {
                for key in Self::port_occupant_s3d_keys(occ, zoom, rotation) {
                    let tgi = (key.type_id, key.group_id, key.instance_id);
                    if self.port_memo.models.borrow().contains_key(&tgi) {
                        continue;
                    }
                    let Some(p) = self.port_predecode.as_mut() else { return };
                    if p.request(tgi, port_predecode::PortPredecodeSource::Lookup) {
                        self.port_predecode_sent.push(tgi);
                    }
                }
            }
        }
    }

    /// Only in Avenue (live play, with the pre-decode pool): queues the 3D keys of the occupants of
    /// a cell the load just queued on the pool ([`PortPredecodeSource::Lookup`]), so the
    /// decompression of the records the screen's models are built from overlaps across cores while
    /// the loader goes on, instead of happening one record at a time when each model is built.
    /// At most [`PORT_PREDECODE_IN_FLIGHT`] unanswered; a key the memo already holds is skipped.
    /// Never touches an occupant or the memo.
    ///
    /// [`PortPredecodeSource::Lookup`]: port_predecode::PortPredecodeSource::Lookup
    fn port_predecode_feed(&mut self, occupants: &[Rc<dyn OccupantInterface>]) {
        if self.port_predecode.is_none() || !self.port_memo.enabled() {
            return;
        }
        let (zoom, rotation) = (self.zoom, self.rotation.cast_signed());
        if let Some(p) = self.port_predecode.as_mut() {
            p.poll();
            self.port_predecode_sent.retain(|&k| p.take(k).is_none());
        }
        for occ in occupants {
            for key in Self::port_occupant_s3d_keys(occ, zoom, rotation) {
                if self.port_predecode_sent.len() >= PORT_PREDECODE_IN_FLIGHT {
                    return;
                }
                let tgi = (key.type_id, key.group_id, key.instance_id);
                if self.port_memo.models.borrow().contains_key(&tgi) {
                    continue;
                }
                let Some(p) = self.port_predecode.as_mut() else { return };
                if p.request(tgi, port_predecode::PortPredecodeSource::Lookup) {
                    self.port_predecode_sent.push(tgi);
                }
            }
        }
    }

    /// Grows the rectangle by the larger of `expand_min_cells[i]` and `(int)(memory * expand_memory_factors[i])`.
    /// System memory is read via [`crate::model_maker::system_memory`] (its second output), as in the model maker.
    pub fn expand_load_rect(&self, rect: &mut GridRect<i32>, i: i32) {
        let memory = crate::model_maker::system_memory().map(|(_, mb)| mb);
        self.expand_load_rect_with(rect, i, memory);
    }

    /// The body of [`Self::expand_load_rect`] with the system-memory result (`None` when memory is unavailable; `Some(mb)` is the memory value, converted to float).
    pub fn expand_load_rect_with(&self, rect: &mut GridRect<i32>, i: i32, memory: Option<u32>) {
        let i = (i as isize).cast_unsigned();
        let cells = match memory {
            None => 0u32,
            Some(m) => cvtt(m.to_f32_lossy() * self.expand_memory_factors[i]).cast_unsigned(),
        };
        let min_cells = self.expand_min_cells[i];
        let d = (if cells < min_cells { min_cells } else { cells }).cast_signed();
        rect.x1 = rect.x1.wrapping_sub(d);
        rect.y1 = rect.y1.wrapping_sub(d);
        rect.x2 = rect.x2.wrapping_add(d);
        rect.y2 = rect.y2.wrapping_add(d);
    }
}

#[cfg(test)]
mod tests;

pub mod port_built_cells;
pub mod port_predecode;

thread_local! {
    /// Only in Avenue (live play): the city's model background loader, for the renderer's city-load
    /// prebuild ([`crate::render_3d::Render3D::port_prebuild_zoom_scenes`]); only the game
    /// thread loads.
    static PORT_LIVE_LOADER: RefCell<Weak<RefCell<ModelBackgroundLoader>>> = const { RefCell::new(Weak::new()) };
}

/// Only in Avenue: makes `loader` the one [`port_live_loader`] answers (None: no loader).
pub fn set_port_live_loader(loader: Option<&Rc<RefCell<ModelBackgroundLoader>>>) {
    PORT_LIVE_LOADER.with(|l| *l.borrow_mut() = loader.map_or_else(Weak::new, Rc::downgrade));
}

/// Only in Avenue: the live model background loader, if any (see [`set_port_live_loader`]).
pub fn port_live_loader() -> Option<Rc<RefCell<ModelBackgroundLoader>>> {
    PORT_LIVE_LOADER.with(|l| l.borrow().upgrade())
}

/// Only in Avenue: how many cells the prewarm's look-ahead
/// ([`ModelBackgroundLoader::port_predecode_ahead_tick`]) runs in front of it: far enough that the worker
/// finishes a cell's records before the prewarm reaches it, near enough that a zoom change wastes little.
pub const PORT_PREDECODE_AHEAD_CELLS: u32 = 32;
/// Only in Avenue: the look-ahead's unanswered pre-decode requests at most (bounds the worker's
/// queue and the answers held until drained).
pub const PORT_PREDECODE_IN_FLIGHT: usize = 256;

#[cfg(test)]
mod tests_b0444;

#[cfg(test)]
mod tests_memo_cap {
    use super::*;

    fn key(i: usize) -> PersistResourceKey {
        PersistResourceKey { type_id: 1, group_id: 2, instance_id: u32::try_from(i).expect("small") }
    }

    /// Behaviour: while a prebuild holds the memo uncapped, passing the bound forgets nothing;
    /// when the last guard drops the memo is back at the bound, and the bound applies again.
    #[test]
    fn the_memo_keeps_everything_during_a_prebuild_and_trims_after_it() {
        let memo = Rc::new(PortResourceMemo::default());
        memo.set_enabled(true);
        let extra = 100;
        let outer = memo.uncapped();
        let inner = memo.uncapped();
        for i in 0..PORT_MEMO_MAX_MODELS + extra {
            assert!(memo.prewarm(&key(i), || None));
        }
        assert_eq!(memo.len(), PORT_MEMO_MAX_MODELS + extra);
        drop(inner);
        assert_eq!(memo.len(), PORT_MEMO_MAX_MODELS + extra, "an outer guard is still alive");
        drop(outer);
        assert_eq!(memo.len(), PORT_MEMO_MAX_MODELS, "trimmed to the bound, not started over");
        assert!(memo.prewarm(&key(usize::from(u16::MAX)), || None));
        assert_eq!(memo.len(), 1, "capped again: a full memo starts over");
    }

    /// Behaviour: trimming drops the resources nothing else holds before any that are in use.
    #[test]
    fn trimming_drops_unused_resources_first() {
        let in_use = Rc::new(0u32);
        let mut models = std::collections::BTreeMap::new();
        models.insert(1, Some(in_use.clone()));
        models.insert(2, Some(Rc::new(2u32)));
        models.insert(3, None);
        models.insert(4, Some(Rc::new(4u32)));
        assert_eq!(trim_memo(&mut models, 2).len(), 2);
        assert_eq!(models.keys().copied().collect::<Vec<_>>(), [1, 3]);
        assert_eq!(trim_memo(&mut models, 1).len(), 1);
        assert_eq!(models.len(), 1);
        assert!(trim_memo(&mut models, 5).is_empty());
    }
}

#[cfg(test)]
mod tests_state {
    use super::*;
    use av_iface::types::ResponseCurve_ResponseCurveData as CurvePoint;

    fn assert_send_sync<T: Send + Sync>() {}

    fn curve(points: &[(f32, f32)]) -> ResponseCurve {
        ResponseCurve {
            data: points.iter().map(|&(x, y)| CurvePoint { x, y, prev_x: 0.0, prev_y: 0.0, slope: 0.0 }).collect(),
            count: i32::try_from(points.len()).expect("few points"),
        }
    }

    /// The plain-data part of the memo and its flag carry no `Cell`, so they can cross threads.
    #[test]
    fn memo_core_state_is_send_and_sync() {
        assert_send_sync::<PortMemoState>();
        assert_send_sync::<BuildFlag>();
    }

    #[test]
    fn build_flag_replace_returns_the_previous_value() {
        let f = BuildFlag::default();
        assert!(!f.get());
        assert!(!f.replace(true));
        assert!(f.get());
        assert!(f.replace(false));
        f.set(true);
        assert!(f.get());
    }

    #[test]
    fn memo_flags_and_counters_live_in_the_state() {
        let memo = Rc::new(PortResourceMemo::default());
        assert!(!memo.enabled() && !memo.persistent() && memo.is_empty());
        memo.set_enabled(true);
        memo.set_persistent(true);
        assert!(memo.enabled() && memo.persistent());
        let (g1, g2) = (memo.uncapped(), memo.uncapped());
        assert_eq!(memo.st.borrow().uncapped, 2);
        drop(g1);
        drop(g2);
        assert_eq!(memo.st.borrow().uncapped, 0);
        memo.set_enabled(false);
        assert!(!memo.enabled());
        assert_eq!(memo.warmth_mark(), (0, 0, 0));
    }

    /// Prewarming the same key twice counts one hit and loads once.
    #[test]
    fn prewarm_counts_hits_and_clear_forgets_textures() {
        let memo = PortResourceMemo::default();
        let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
        assert!(!memo.prewarm(&key, || None), "off: nothing is remembered");
        memo.set_enabled(true);
        assert!(memo.prewarm(&key, || None));
        assert!(!memo.prewarm(&key, || panic!("a remembered key is not loaded again")));
        assert_eq!(memo.warmth_mark(), (1, 0, 1));
        assert!(memo.model(&key).is_none(), "remembered as missing");
        memo.with_textures_seen(|seen| {
            seen.insert((7, 8));
        });
        assert_eq!(memo.textures_warmed(), 1);
        memo.clear();
        assert_eq!((memo.len(), memo.textures_warmed()), (0, 0));
    }

    #[test]
    fn trim_memo_drops_unshared_resources_first() {
        let shared = Rc::new(1i32);
        let mut m = std::collections::BTreeMap::new();
        m.insert(1u32, Some(shared.clone()));
        m.insert(2u32, Some(Rc::new(2)));
        m.insert(3u32, None);
        assert!(trim_memo(&mut m, 3).is_empty());
        let removed = trim_memo(&mut m, 2);
        assert_eq!(removed.len(), 1);
        assert!(m.contains_key(&1) && m.contains_key(&3), "the shared one stays, the unshared one went");
        assert_eq!(trim_memo(&mut m, 0).len(), 2);
        assert!(m.is_empty());
    }

    #[test]
    fn diagonal_factor_clamps_the_zoom() {
        for z in 0..5 {
            assert_eq!(diagonal_cells_per_pixel(z), DIAGONAL_SCREEN_CELLS_PER_PIXEL[usize::try_from(z).unwrap()]);
        }
        assert_eq!(diagonal_cells_per_pixel(-1), DIAGONAL_SCREEN_CELLS_PER_PIXEL[0]);
        assert_eq!(diagonal_cells_per_pixel(i32::MIN), DIAGONAL_SCREEN_CELLS_PER_PIXEL[0]);
        assert_eq!(diagonal_cells_per_pixel(99), DIAGONAL_SCREEN_CELLS_PER_PIXEL[4]);
        assert_eq!(diagonal_cells_per_pixel(i32::MAX), DIAGONAL_SCREEN_CELLS_PER_PIXEL[4]);
    }

    /// The cache answers like the curve it was built from, keeps one entry per distinct point set and stays bounded.
    #[test]
    fn curve_cache_matches_a_fresh_curve_and_is_bounded() {
        let mut cache = CurveCache::default();
        let c = curve(&[(0.0, 0.0), (2.0, 10.0)]);
        let first = cache.output(&c, 1.0);
        assert_eq!(cache.output(&c, 1.0), first, "the second call is a cache hit");
        assert_eq!(cache.entries.len(), 1);
        let mut fresh = ::av_lib::response_curve::ResponseCurve::new();
        fresh.set_data(&[
            ::av_lib::response_curve::CurveControlPoint { x: 0.0, y: 0.0 },
            ::av_lib::response_curve::CurveControlPoint { x: 2.0, y: 10.0 },
        ]);
        assert_eq!(first, fresh.get_output_value(1.0));
        for i in 0..40u8 {
            let _ = cache.output(&curve(&[(0.0, f32::from(i)), (2.0, 1.0)]), 0.5);
        }
        assert_eq!(cache.entries.len(), CURVE_CACHE_LEN);
        let empty = curve(&[]);
        let _ = cache.output(&empty, 3.0);
    }
}
