//! The hit manager's service priority is 499999. It overrides the 499990 passed to the base service constructor.
//! Init registers the two default sems, creates the global register set {`0xEBFEE345`, `0xFC45CAF7`, `0x0BFD8404`}, the track defaults {`0x0B8D821A`, `0xFC45CAF7`, `0xAB903A1B`} (54 table entries), and the channel defaults {`0xEBFEE345`, `0xFC45CAF7`, `0xCB954E2C`} (value `-11757634` = 0, then 29 entries), then registers all three with the resource manager.
//! Init stores only the persist-resource pointer of the global register set. The property-set pointer used by `GetRegisterVal` and `SetRegisterVal` is never assigned, so here `GetRegisterVal` returns 0 and `SetRegisterVal` does nothing. The game never reaches these calls: the only unconditional callers are the two default sems, which the game layer replaces before any track exists. `DuckMapSetSndobPri` writes only when the duck map changes (duck and unduck opcodes, absent from shipped .hit files), and nothing calls Pause or `DuckMapRemoveAll`.
//! `GetHitList` looks up the groups associated with type `0x7B1ACFCD`. The [`HitManTypeGroups`] INI section passes (group, type), so only [`DBSegmentDirectoryFiles`] creates that association.
//! `RemoveFromActiveTrackList` removes the first element regardless of its argument. `AddToActiveTrackList` calls it first.
//! The default flow error handler kills the track and sets its error condition.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use framework::random::Random;
use persist::ResourceKey;

use crate::com::{self, Object, thin};
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::*;
use crate::property_set::PropertySet;
use crate::resources::{self, Resource};
use crate::rzutil::atouint32_hex;

use super::any;
use super::channel::HitChannel;
use super::control_group::HitControlGroup;
use super::data_block::{CodePtr, HitTrackDataBlock};
use super::hit_list::HitList;
use super::ini::DbSegment;
use super::regs;
use super::resource::HitPropertySetResource;
use super::sem::{HitSem2dDefault, HitSem3dDefault, HitSemInterface};
use super::track::HitTrackPlayer;
use framework::cast::*;

/// The track flow error handler (`void (*)(cIHitTrackPlayer*, const char*)`).
pub type TrackFlowErrorHandler = fn(&Rc<HitTrackPlayer>, &str);

/// Kills the track, then calls `SetErrorCondition`.
pub fn handle_track_flow_control_error(track: &Rc<HitTrackPlayer>, _msg: &str) {
    HitTrackPlayer::as_snd(track).kill();
    track.set_error_condition();
}

/// cIHitAppDataRequestHandler: the game's answer to track data requests
/// (opcode 72). Registered by the application, not by the sound module.
pub trait HitAppDataRequestHandler {
    /// GetSourceDataField(object, field, &out).
    fn get_source_data_field(&self, object: i32, field: i32) -> Option<i32>;
}

/// Plain-data state of the hit manager (no `Rc`, callbacks or trait objects).
pub(crate) struct HitManState {
    pub(crate) service_id: u32,
    pub(crate) running: bool,
    /// f30
    pub(crate) init: bool,
    /// f31 (`IsPaused`; never written).
    pub(crate) paused: bool,
    /// fb0: duck map (SndInterface address → priority).
    pub(crate) duck_map: BTreeMap<usize, i32>,
    /// f130
    pub(crate) random: Random,
    /// f148
    pub(crate) flow_error_handler: TrackFlowErrorHandler,
    /// f198: type → groups.
    pub(crate) type_groups: BTreeMap<u32, Vec<u32>>,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<HitManState>();
};

pub struct HitMan {
    /// Plain-data state; never borrowed across calls out.
    st: RefCell<HitManState>,
    /// f48
    sys: RefCell<Option<Rc<SndSys>>>,
    /// f50
    active_tracks: RefCell<Option<VecDeque<Rc<dyn SndInterface>>>>,
    /// f78: the global register set resource.
    global_regs: RefCell<Option<Rc<HitPropertySetResource>>>,
    /// f80: never assigned in the original (see the module doc).
    global_regs_set: RefCell<Option<Rc<PropertySet>>>,
    /// f88 / f90 and f98 / fa0
    track_defaults: RefCell<Option<Rc<HitPropertySetResource>>>,
    channel_defaults: RefCell<Option<Rc<HitPropertySetResource>>>,
    /// fa8
    source_data_handler: RefCell<Option<Rc<dyn HitAppDataRequestHandler>>>,
    /// fc8: allocated channels.
    channels: RefCell<Vec<Rc<dyn SndInterface>>>,
    /// fe0: sems by id.
    sems: RefCell<BTreeMap<u32, Rc<dyn HitSemInterface>>>,
    /// ff8: track data blocks (front = most recent).
    data_blocks: RefCell<VecDeque<Rc<HitTrackDataBlock>>>,
    /// f118: sequence groups.
    sequence_groups: RefCell<BTreeMap<u32, Rc<dyn SndInterface>>>,
    /// f168
    control_groups: RefCell<BTreeMap<i32, Rc<HitControlGroup>>>,
    /// f180
    db_segments: RefCell<BTreeMap<u32, DbSegment>>,
    /// f1b0 / f1f0
    sem_2d: Rc<HitSem2dDefault>,
    sem_3d: Rc<HitSem3dDefault>,
}

impl HitMan {
    /// `CreatecHitMan` (CLSID 2065422739): Random(-1) is time-seeded.
    pub fn new() -> Rc<Self> {
        Rc::new(HitMan {
            st: RefCell::new(HitManState {
                service_id: ids::SERVICE_HITMAN,
                running: false,
                init: false,
                paused: false,
                duck_map: BTreeMap::new(),
                random: Random::new(u32::MAX),
                flow_error_handler: handle_track_flow_control_error,
                type_groups: BTreeMap::new(),
            }),
            sys: RefCell::new(None),
            active_tracks: RefCell::new(None),
            global_regs: RefCell::new(None),
            global_regs_set: RefCell::new(None),
            track_defaults: RefCell::new(None),
            channel_defaults: RefCell::new(None),
            source_data_handler: RefCell::new(None),
            channels: RefCell::new(Vec::new()),
            sems: RefCell::new(BTreeMap::new()),
            data_blocks: RefCell::new(VecDeque::new()),
            sequence_groups: RefCell::new(BTreeMap::new()),
            control_groups: RefCell::new(BTreeMap::new()),
            db_segments: RefCell::new(BTreeMap::new()),
            sem_2d: Rc::new(HitSem2dDefault),
            sem_3d: Rc::new(HitSem3dDefault),
        })
    }

    pub fn me(self: &Rc<Self>) -> Rc<HitMan> {
        Rc::clone(self)
    }

    /// Reseeds Random (tests; the original seeds with -1 = time).
    pub fn seed_random(&self, seed: u32) {
        self.st.borrow_mut().random.seed(seed);
    }

    // -- system service ------------------------------------------------------

    pub fn get_service_id(&self) -> u32 {
        self.st.borrow().service_id
    }
    pub fn set_service_id(&self, id: u32) {
        self.st.borrow_mut().service_id = id;
    }
    /// `cHitMan::GetServicePriority`: 499999.
    pub fn get_service_priority(&self) -> i32 {
        499999
    }
    pub fn is_service_running(&self) -> bool {
        self.st.borrow().running
    }
    pub fn set_service_running(&self, b: bool) {
        self.st.borrow_mut().running = b;
    }

    /// `cHitMan::Init`.
    pub fn init(&self) -> bool {
        if self.st.borrow().init {
            return true;
        }
        self.register_sem(self.sem_2d.clone());
        self.register_sem(self.sem_3d.clone());
        *self.sys.borrow_mut() = com::snd_sys();
        *self.active_tracks.borrow_mut() = Some(VecDeque::new());
        let gkey =
            resources::key(ids::TYPE_HITPROPERTYSET, ids::GROUP_HITMAN_DEFAULTS, ids::INSTANCE_HIT_GLOBAL_REGISTERS);
        let g = HitPropertySetResource::new_plain(gkey);
        resources::register_resource(&gkey, Resource::PropertySet(g.clone()));
        *self.global_regs.borrow_mut() = Some(g);
        let tkey = resources::key(ids::TYPE_TRACKDEF, ids::GROUP_HITMAN_DEFAULTS, ids::INSTANCE_HIT_TRACK_DEFAULTS);
        let t = HitPropertySetResource::new_track(tkey);
        resources::register_resource(&tkey, Resource::PropertySet(t.clone()));
        let ts = t.property_set();
        for (p, v) in regs::TRACK_PROPERTY_DEFAULTS {
            any::set_u32(&ts, p.cast_unsigned(), v.cast_unsigned());
        }
        *self.track_defaults.borrow_mut() = Some(t);
        let ckey =
            resources::key(ids::TYPE_HITPROPERTYSET, ids::GROUP_HITMAN_DEFAULTS, ids::INSTANCE_HIT_CHANNEL_DEFAULTS);
        let c = HitPropertySetResource::new_track(ckey);
        resources::register_resource(&ckey, Resource::PropertySet(c.clone()));
        let cs = c.property_set();
        any::set_u32(&cs, regs::PARENT.cast_unsigned(), 0);
        for (p, v) in regs::CHANNEL_PROPERTY_DEFAULTS {
            any::set_u32(&cs, p.cast_unsigned(), v.cast_unsigned());
        }
        *self.channel_defaults.borrow_mut() = Some(c);
        self.st.borrow_mut().init = true;
        true
    }

    /// `cHitMan::Shutdown`.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().init {
            return true;
        }
        let g = std::mem::take(&mut *self.sequence_groups.borrow_mut());
        drop(g);
        let list = self.active_tracks.borrow_mut().take();
        if let Some(list) = list {
            for s in &list {
                s.kill();
            }
        }
        self.st.borrow_mut().type_groups.clear();
        let a = self.track_defaults.borrow_mut().take();
        drop(a);
        let b = self.channel_defaults.borrow_mut().take();
        drop(b);
        let h = self.source_data_handler.borrow_mut().take();
        drop(h);
        let s = std::mem::take(&mut *self.sems.borrow_mut());
        drop(s);
        let d = std::mem::take(&mut *self.data_blocks.borrow_mut());
        drop(d);
        let db = std::mem::take(&mut *self.db_segments.borrow_mut());
        drop(db);
        self.st.borrow_mut().init = false;
        true
    }

    /// Pause: `DuckMapRemoveAll`.
    pub fn pause(&self) -> bool {
        self.duck_map_remove_all();
        true
    }
    pub fn unpause(&self) -> bool {
        true
    }
    pub fn is_paused(&self) -> bool {
        self.st.borrow().paused
    }

    // -- track data ------------------------------------------------------------

    /// Registers a track data block: any earlier registration of it is removed, then it is pushed to the front.
    pub fn register_track_data_block(&self, b: Rc<HitTrackDataBlock>) -> bool {
        self.remove_track_data_block(&b);
        self.data_blocks.borrow_mut().push_front(b);
        true
    }

    /// `RemoveTrackDataBlock`: every occurrence.
    pub fn remove_track_data_block(&self, b: &Rc<HitTrackDataBlock>) -> bool {
        self.data_blocks.borrow_mut().retain(|x| !Rc::ptr_eq(x, b));
        true
    }

    /// `GetTrackDataBlockAndOffset`: the first block (front first) having the
    /// entry point.
    pub fn get_track_data_block_and_offset(&self, id: u32) -> Option<(Rc<HitTrackDataBlock>, u32)> {
        let blocks = self.data_blocks.borrow().clone();
        blocks.into_iter().find_map(|b| b.get_entry_point_offset(id).map(|o| (b, o)))
    }

    /// `TrackDataEntryPoint`: block data + offset, NULL when unknown.
    pub fn track_data_entry_point(&self, id: u32) -> Option<CodePtr> {
        self.get_track_data_block_and_offset(id).map(|(b, o)| CodePtr::new(b.data_start_address(), o as usize))
    }

    /// The registered blocks (diagnostics / tests).
    pub fn track_data_blocks(&self) -> Vec<Rc<HitTrackDataBlock>> {
        self.data_blocks.borrow().iter().cloned().collect()
    }

    pub fn load_hit_file(&self, path: &str) -> bool {
        let blocks = self.data_blocks.borrow().clone();
        if blocks.iter().any(|b| b.get_filename() == path) {
            return false;
        }
        if let Some(key) = Self::filepath_has_embedded_key(path)
            && self.parse_hit_file_from_igz_persist_record_as_igz_file(&key)
        {
            return true;
        }
        match std::fs::read(path) {
            Ok(data) => self.parse_hit_file(path, data),
            Err(_) => false,
        }
    }

    /// Checks for an embedded key: three runs of 8 hex digits, each scan resuming at the last digit of the previous run. Each run is parsed as hex and must be non-zero.
    pub fn filepath_has_embedded_key(path: &str) -> Option<ResourceKey> {
        let s = path.as_bytes();
        let len = s.len();
        let is_hex = |c: u8| b"0123456789abcdefABCDEF\0".contains(&c);
        let mut start: i64 = -7;
        let mut vals = [0u32; 3];
        for v in &mut vals {
            let mut run = 0;
            loop {
                let i = start + 7;
                if i < 0 || i.wrap::<usize>() >= len {
                    return None;
                }
                run = if is_hex(s[i.wrap::<usize>()]) { run + 1 } else { 0 };
                if run == 8 {
                    break;
                }
                start += 1;
            }
            let text = std::str::from_utf8(&s[start.wrap::<usize>()..]).unwrap_or("");
            *v = atouint32_hex(text);
            if *v == 0 {
                return None;
            }
        }
        Some(ResourceKey { type_id: vals[0], group_id: vals[1], instance_id: vals[2] })
    }

    /// `ParseHitFileFromPersistRecordAsFile`: the record parsed as a
    /// file. The record-as-file adapter's path is not known; the block gets
    /// an empty file name.
    pub fn parse_hit_file_from_igz_persist_record_as_igz_file(&self, key: &ResourceKey) -> bool {
        match resources::read_record(key) {
            Some(data) => self.parse_hit_file("", data),
            None => false,
        }
    }

    /// The whole file becomes the data block, so entry offsets are relative to the file start. Entry points are the (id, offset) pairs that follow the first "ENTP" (found by a byte-wise search) up to "EENT". The debug info service receives the file.
    /// A preliminary scan for "TRAX" in 4-byte steps has no effect.
    pub fn parse_hit_file(&self, name: &str, file_bytes: Vec<u8>) -> bool {
        let file_bytes: Rc<[u8]> = Rc::from(file_bytes.into_boxed_slice());
        let block = HitTrackDataBlock::new();
        block.set_filename(name);
        block.set_data_block(file_bytes.clone());
        self.register_track_data_block(block.clone());
        let n = file_bytes.len();
        let rd = |p: usize| -> u32 {
            let mut b = [0u8; 4];
            for (k, x) in b.iter_mut().enumerate() {
                *x = file_bytes.get(p + k).copied().unwrap_or(0);
            }
            u32::from_le_bytes(b)
        };
        const ENTP: u32 = 1347702341;
        const EENT: u32 = 1414415685;
        let mut p = 0usize;
        if n != 0 {
            loop {
                if rd(p) != ENTP {
                    p += 1;
                }
                if p >= n || rd(p) == ENTP {
                    break;
                }
            }
        }
        if p < n {
            let mut q = p + 4;
            while q < n && rd(q) != EENT {
                block.add_entry_point(rd(q), rd(q + 4));
                q += 8;
            }
        }
        if let Some(dbg) = super::hit_debug_info() {
            dbg.load_debug_info(name, &file_bytes);
        }
        true
    }

    /// The path, which never includes a drive, is expanded against the default directory and upper-cased. The first block whose filename matches is removed.
    /// Filenames are stored using the alternate directory, so a block only matches when both directories are the same, which is always true.
    /// The block's bytes are not freed, so running tracks keep their shared copy.
    pub fn unload_hit_file(&self, path: &str) -> bool {
        let up = crate::rzutil::hit_fullpath_upper(path, &crate::rzutil::ddir());
        let mut blocks = self.data_blocks.borrow_mut();
        if let Some(i) = blocks.iter().position(|b| b.get_filename() == up) {
            blocks.remove(i);
        }
        true
    }

    // -- objects ---------------------------------------------------------------

    /// `CreateTrackPlayer`: a new track player.
    pub fn create_track_player(&self) -> Rc<HitTrackPlayer> {
        HitTrackPlayer::new()
    }

    /// AllocChannel(iid): a new cHitChannel as SndInterface (the iid is
    /// ignored), kept in the channel list. Lifetime divergence: in the
    /// original the list holds the only reference and `FreeChannel`'s Release
    /// destroys the channel; here a caller's `Rc` keeps it alive after
    /// `FreeChannel`. Nothing in the binary's VM path allocates channels this
    /// way (notes get theirs through `GetSound`).
    pub fn alloc_channel(&self, _iid: u32) -> Option<Rc<dyn SndInterface>> {
        let s: Rc<dyn SndInterface> = HitChannel::new();
        self.channels.borrow_mut().push(s.clone());
        Some(s)
    }

    /// FreeChannel(snd).
    pub fn free_channel(&self, snd: &Rc<dyn SndInterface>) {
        let mut c = self.channels.borrow_mut();
        if let Some(i) = c.iter().position(|x| thin(x) == thin(snd)) {
            let old = c.remove(i);
            drop(c);
            drop(old);
        }
    }

    // -- sems --------------------------------------------------------------------

    /// `RegisterSem`: `map[GetId()] = sem`; returns `GetId()` != 0.
    pub fn register_sem(&self, sem: Rc<dyn HitSemInterface>) -> bool {
        let id = sem.get_id();
        let old = self.sems.borrow_mut().insert(id, sem);
        drop(old);
        id != 0
    }
    pub fn remove_sem(&self, id: u32) -> bool {
        let old = self.sems.borrow_mut().remove(&id);
        old.is_some()
    }
    pub fn remove_all_sems(&self) -> bool {
        let old = std::mem::take(&mut *self.sems.borrow_mut());
        drop(old);
        true
    }
    /// GetSem(id).
    pub fn get_sem(&self, id: u32) -> Option<Rc<dyn HitSemInterface>> {
        self.sems.borrow().get(&id).cloned()
    }
    pub fn num_sems(&self) -> u32 {
        self.sems.borrow().len().trunc::<u32>()
    }
    /// GetSemAt(i) (map order; out of range reads the end node in the
    /// original — here None).
    pub fn get_sem_at(&self, i: u32) -> Option<Rc<dyn HitSemInterface>> {
        self.sems.borrow().values().nth(i as usize).cloned()
    }

    /// Calls `UpdateView` on every update target that supports the view-update interface, including channels as well as tracks.
    pub fn update_view(&self) {
        let Some(sys) = self.sys.borrow().clone() else { return };
        sys.enumerate_targets(&mut |t| {
            if let Some(v) = t.clone().query_view_update_target() {
                v.update_view();
            }
            true
        });
    }

    /// The hit list `id`: the first one found among the groups associated
    /// with the hit list resource type.
    pub fn get_hit_list(&self, id: u32) -> Option<Rc<HitList>> {
        let groups = self.st.borrow().type_groups.get(&ids::TYPE_HITLIST).cloned()?;
        for g in groups {
            let key = resources::key(ids::TYPE_HITLIST, g, id);
            if let Some(l) = resources::get_resource(&key).and_then(|r| r.hit_list()) {
                return Some(l);
            }
        }
        None
    }

    // -- duck map ------------------------------------------------------------

    pub fn duck_map_set_sndob_pri(&self, snd: &Rc<dyn SndInterface>, pri: i32) {
        if !self.st.borrow().init {
            return;
        }
        let a = thin(snd);
        let found = self.st.borrow().duck_map.get(&a).copied();
        if pri == 0 {
            if found.is_none() {
                return;
            }
            self.st.borrow_mut().duck_map.remove(&a);
        } else {
            self.st.borrow_mut().duck_map.insert(a, pri);
            if found == Some(pri) {
                return;
            }
        }
        let m = self.duck_map_max_pri();
        self.set_register_val(27, m);
        self.update_view();
    }

    /// `DuckMapMaxPri`: the largest priority, at least 0.
    pub fn duck_map_max_pri(&self) -> i32 {
        self.st.borrow().duck_map.values().fold(0, |m, &v| if v > m { v } else { m })
    }

    pub fn duck_map_sndob_pri(&self, snd: &Rc<dyn SndInterface>) -> i32 {
        self.st.borrow().duck_map.get(&thin(snd)).copied().unwrap_or(0)
    }

    pub fn duck_map_remove_all(&self) {
        self.st.borrow_mut().duck_map.clear();
        self.set_register_val(27, 0);
        self.update_view();
    }

    // -- groups --------------------------------------------------------------

    /// Sets the sound for a sequence group. Passing None removes the entry rather than storing a null sound. The VM always passes a sound, so this is unreachable from scripts.
    pub fn set_sequence_group_snd(&self, g: u32, snd: Option<Rc<dyn SndInterface>>) {
        let old = match snd {
            Some(s) => self.sequence_groups.borrow_mut().insert(g, s),
            None => self.sequence_groups.borrow_mut().remove(&g),
        };
        drop(old);
    }

    pub fn get_sequence_group_snd(&self, g: u32) -> Option<Rc<dyn SndInterface>> {
        self.sequence_groups.borrow().get(&g).cloned()
    }

    /// ControlGroup(id): created on first use (volume 1024).
    pub fn control_group(&self, id: i32) -> Rc<HitControlGroup> {
        self.control_groups.borrow_mut().entry(id).or_insert_with(|| HitControlGroup::new(id)).clone()
    }

    /// AddToControlGroup(group, track).
    pub fn add_to_control_group(&self, group: i32, track: i32) -> bool {
        self.control_group(group).add_track(track);
        true
    }

    // -- app data ----------------------------------------------------------

    pub fn register_source_data_request_handler(&self, h: Option<Rc<dyn HitAppDataRequestHandler>>) -> bool {
        let old = std::mem::replace(&mut *self.source_data_handler.borrow_mut(), h);
        drop(old);
        true
    }
    pub fn get_source_data_request_handler(&self) -> Option<Rc<dyn HitAppDataRequestHandler>> {
        self.source_data_handler.borrow().clone()
    }
    /// `GetSourceDataField`: the handler's answer. Without a handler the
    /// original dereferences NULL; here the request fails.
    pub fn get_source_data_field(&self, object: i32, field: i32) -> Option<i32> {
        let h = self.source_data_handler.borrow().clone()?;
        h.get_source_data_field(object, field)
    }

    // -- active tracks ---------------------------------------------------------

    /// Removes any existing entry first, then appends the sound. Unlike the original, the list holds a strong reference, so the sound stays alive while it is listed.
    /// Nothing in the game calls `AddToActiveTrackList`, `RemoveFromActiveTrackList`, or `ActiveTrackList`.
    pub fn add_to_active_track_list(&self, snd: Rc<dyn SndInterface>) -> bool {
        self.remove_from_active_track_list(&snd);
        if let Some(l) = self.active_tracks.borrow_mut().as_mut() {
            l.push_back(snd);
        }
        true
    }
    /// Removes the first element (the argument is not used).
    pub fn remove_from_active_track_list(&self, _snd: &Rc<dyn SndInterface>) -> bool {
        let old = self.active_tracks.borrow_mut().as_mut().and_then(std::collections::VecDeque::pop_front);
        drop(old);
        true
    }
    pub fn active_track_list(&self) -> Vec<Rc<dyn SndInterface>> {
        self.active_tracks.borrow().as_ref().map_or_default(|l| l.iter().cloned().collect())
    }

    // -- errors, registers, misc ---------------------------------------------------

    pub fn set_track_flow_error_handler(&self, f: TrackFlowErrorHandler) {
        self.st.borrow_mut().flow_error_handler = f;
    }
    pub fn handle_track_flow_error(&self, track: &Rc<HitTrackPlayer>, msg: &str) {
        let handler = self.st.borrow().flow_error_handler;
        handler(track, msg);
    }

    /// `cHitMan::SetRegisterVal` (f80, empty in the original game: no-op here).
    pub fn set_register_val(&self, id: i32, v: i32) -> bool {
        if let Some(s) = self.global_regs_set.borrow().clone() {
            any::set_u32(&s, id.cast_unsigned(), v.cast_unsigned());
        }
        true
    }

    /// `cHitMan::GetRegisterVal` (f80, empty in the original game: 0 here).
    pub fn get_register_val(&self, id: i32) -> i32 {
        match self.global_regs_set.borrow().clone() {
            Some(s) => any::value_u32(&s, id.cast_unsigned()).unwrap_or(0).cast_signed(),
            None => 0,
        }
    }

    /// Random(a, b) = RandomUint32Uniform(a - b) + b.
    pub fn random(&self, a: i32, b: i32) -> i32 {
        (self.st.borrow_mut().random.random_uint32_uniform(a.wrapping_sub(b).cast_unsigned()).cast_signed())
            .wrapping_add(b)
    }

    /// Callback(a, b): 0.
    pub fn callback(&self, _a: i32, _b: i32) -> i32 {
        0
    }

    // -- DB segments and type groups -----------------------------------------------

    /// Adds a DB segment under the given id. Passing None removes the entry rather than storing a null segment, which `FindDBSegment` would dereference. The INI always passes a segment, so this is unreachable from it.
    pub fn add_db_segment(&self, id: u32, seg: Option<DbSegment>) {
        let old = match seg {
            Some(s) => self.db_segments.borrow_mut().insert(id, s),
            None => self.db_segments.borrow_mut().remove(&id),
        };
        drop(old);
    }
    /// The DB segment added under `id`.
    pub fn find_db_segment(&self, id: u32) -> Option<DbSegment> {
        self.db_segments.borrow().get(&id).cloned()
    }
    pub fn remove_db_segment(&self, id: u32) {
        let old = self.db_segments.borrow_mut().remove(&id);
        drop(old);
    }
    /// AddTypeToGroupAssociation(type, group): appended when absent.
    pub fn add_type_to_group_association(&self, t: u32, g: u32) -> bool {
        let mut st = self.st.borrow_mut();
        let l = st.type_groups.entry(t).or_default();
        if !l.contains(&g) {
            l.push(g);
        }
        true
    }
    /// The type → groups map (diagnostics / tests).
    pub fn type_groups(&self) -> BTreeMap<u32, Vec<u32>> {
        self.st.borrow().type_groups.clone()
    }

    pub fn track_defaults(&self) -> Option<Rc<PropertySet>> {
        self.track_defaults.borrow().as_ref().map(|r| r.property_set())
    }
    pub fn channel_defaults(&self) -> Option<Rc<PropertySet>> {
        self.channel_defaults.borrow().as_ref().map(|r| r.property_set())
    }
    pub fn is_init(&self) -> bool {
        self.st.borrow().init
    }
}

crate::concrete_face!(HitMan = ids::IID_IHITMAN);

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn hitman_state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<HitManState>();
    }

    #[test]
    fn type_groups_append_once() {
        let h = HitMan::new();
        assert!(h.add_type_to_group_association(1, 5));
        assert!(h.add_type_to_group_association(1, 5));
        assert!(h.add_type_to_group_association(1, 6));
        assert_eq!(h.type_groups().get(&1), Some(&vec![5, 6]));
        assert!(!h.is_init() && !h.is_paused() && !h.is_service_running());
    }
}

impl Object for HitMan {
    framework::interfaces! { HitMan {
        id ids::IID_IHITMAN => |s| s.clone() as framework::DynObj,
        dyn Object,
        id ids::IID_IGZSYSTEMSERVICE => |s| s.clone() as framework::DynObj,
    } }
}

#[cfg(test)]
mod tests;
