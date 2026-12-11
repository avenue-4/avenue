//! Audio scape manager. Layers (`TLayer`) hold groups (`TGroup`) of nearby instances (`TInstance`) and the sounds (`TSoundDef`) a group plays while its instance count is inside the sound's range.
//! Intentional divergences:
//! - Pointer lists become `Vec<Box<T>>` in the same order (push back, iterate from the start, erase in the middle). Counters kept beyond the list size stay as fields.
//! - The critical sections are replaced by a `RefCell` around the state. Methods are reached only through the service interface, and the only users are `AmbienceManager` and the event handlers, on the game thread (messages and the framework tick). The sound system has its own mixing thread, but it only receives `PostEvent` and never calls back here, so no other thread touches this state. The type is `Rc` (not `Send`), so the compiler guarantees a single thread.
//! - Calls to its own methods (clearing, creating layers, inserting instances) are direct calls, since there is no subclass.
//! - Each sound definition copy gets a unique sound identifier from [`next_sound_handle`].
//! - A negative bin index is ignored here, so that group is skipped.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_api::prelude::ctx;
use av_base::framework::{Service, ServiceRef};
use av_iface::*;

/// CLSID of AudioScapeManager (sc4skel).
pub const CLSID_AUDIO_SCAPE_MANAGER: u32 = 0x29e2797f;
/// SystemServiceInterface (the interface lookup).
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287fb697;
/// Service pointer to `SndSysInterface`, keyed by 274757586 and 600755104.
pub const SID_SND_SYS: u32 = 600755104;
pub const IID_IGZSNDSYS: u32 = 274757586;
/// Service pointer to `SndMgrInterface`, keyed by 989354935 and 452484091.
pub const SID_SND_MGR: u32 = 452484091;
pub const IID_IGZSNDMGR: u32 = 989354935;
/// Service ID set by the constructor: 1239747489.
pub const DEFAULT_SERVICE_ID: u32 = 1239747489;

/// Event ID passed to `SndSysInterface::PostEvent` to start a sound, posted by [`post_start`].
pub const EV_START: u32 = 0xea451903;
/// Volume event, posted by [`post_start`] and [`TGroup::set_volume`].
pub const EV_VOLUME: u32 = 0x4a451915;
/// Stop event, used by [`TGroup::stop_all_sounds`] and [`TGroup::stop`].
pub const EV_STOP: u32 = 1782913288;
/// Position event, posted by [`TGroup::update_positions`]; the center is truncated to an integer.
pub const EV_POSITION: u32 = (-901441265i32).cast_unsigned();

/// Float constant 1.0.
const K_ONE: f32 = 1.0;
/// Float constant 0.0.
const K_ZERO: f32 = 0.0;

/// The sound system (`SndSysInterface`): the scape manager only posts events to it
/// through `PostEvent(id, d1, d2, d3, d4)`.
pub use av_iface::sl::SndSysInterface;
/// The sound manager. Init only stores it in `snd_mgr`.
pub use av_win::ctrl_mgr::SndMgrInterface;

thread_local! {
    /// Sound system handle shared by every instance; it is thread-local and starts as `None`.
    static GP_SND_SYS: RefCell<Option<Rc<dyn SndSysInterface>>> = const { RefCell::new(None) };
}

fn gp_snd_sys() -> Option<Rc<dyn SndSysInterface>> {
    GP_SND_SYS.with(|g| g.borrow().clone())
}

fn set_gp_snd_sys(v: Option<Rc<dyn SndSysInterface>>) {
    let old = GP_SND_SYS.with(|g| std::mem::replace(&mut *g.borrow_mut(), v));
    drop(old);
}

/// Block size of a `TGroup`: 0x78 bytes.
pub const GROUP_ALLOCATOR: u32 = 0x78;
/// Block size of a `TInstance`: 0x10 bytes.
pub const INSTANCE_ALLOCATOR: u32 = 0x10;
/// Percentage zero, 0.0.
pub const K_PERCENTAGE_ZERO: f32 = 0.0;
/// Percentage of one hundred, 1.0.
pub const K_PERCENTAGE_ONE_HUNDRED: f32 = 1.0;

/// Static initialization for this module. The header constants (`K_ZERO`, `K_ONE` and the percentage constants) are `const` here; the color constants are not used by this class and stay with the crate that owns them.
/// The sound system handle goes back to `None`; the Rc's Drop releases it at the end of the thread.
/// Block sizes are [`GROUP_ALLOCATOR`] and [`INSTANCE_ALLOCATOR`]; allocation uses `Box`, so the sizes only document it.
/// The thread-local already starts as `None`, so calling this is optional; it only repeats that state.
pub fn static_init() {
    set_gp_snd_sys(None);
}

/// Sound identifier in place of the address of the tSoundDef copy (divergence: see the module).
pub fn next_sound_handle() -> u32 {
    THREAD_STATE.with(|tls| {
        let h = &tls.next_handle;
        let v = h.get();
        h.set(if v == u32::MAX { 1 } else { v + 1 });
        v
    })
}

use framework::x86::cvttss2si as cvtt;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

/// Euclidean distance; the squared differences are summed in the order dz, then dy and dx.
fn distance(a: &Vector3, b: &Vector3) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    (dz * dz + (dy * dy + dx * dx)).sqrt()
}

/// Copies the given string into a new `EngineString`.
fn copy_string(s: &EngineString) -> EngineString {
    let mut r = EngineString::new();
    r.copy_from(s);
    r
}

/// Timer(4) (ms) as the scape manager uses it: Start in Init, `GetElapsedTime` in `OnTick`.
struct Timer {
    /// When the timer was started (0: stopped)
    start: u64,
    /// Time accumulated so far.
    accumulated: u64,
}

impl Timer {
    fn new() -> Self {
        Timer { start: 0, accumulated: 0 }
    }
    /// Starts the timer, only if it is stopped.
    fn start(&mut self) {
        if self.start == 0 {
            self.start = u64::from(av_win::rz::ticks_ms());
        }
    }
    /// Elapsed time in milliseconds.
    fn get_elapsed_time(&self) -> u32 {
        let mut e = self.accumulated;
        if self.start != 0 {
            e = e.wrapping_sub(self.start).wrapping_add(u64::from(av_win::rz::ticks_ms()));
        }
        e.trunc::<u32>()
    }
}

/// A sound instance, with an id and a position.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TInstance {
    pub id: u32,
    pub pos: Vector3,
}

/// tSoundDef (24 B): range of instance counts in which the sound plays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TSoundDef {
    /// Minimum instance count, compared as unsigned in [`TGroup::handle_sound`].
    pub min: u32,
    /// The maximum.
    pub max: u32,
    pub key: i32,
    /// Which sound this is, by number.
    pub id: u32,
    pub flag: bool,
    /// Set to 50.0 by `RegisterLayerSound`.
    pub volume: f32,
    /// In place of the copy's address (divergence): 0 in the definitions, unique in each copy that plays.
    pub handle: u32,
}

/// A sorting bin. The list of them is `bins`.
#[derive(Clone, Copy, Debug, Default)]
struct SortingBin {
    sum: [f32; 3],
    count: i32,
}

/// tGroup (`malloc(sGroupAllocator)`).
#[derive(Debug)]
pub struct TGroup {
    /// The average position.
    pub center: Vector3,
    /// Total of all positions added together.
    pub sum: Vector3,
    /// How many positions are in the total.
    pub count: u32,
    pub visit_mark_1c: u32,
    /// The radius.
    pub radius: f32,
    /// A list of the instances.
    pub instances: Vec<Box<TInstance>>,
    /// A list of the sounds that are playing.
    pub playing: Vec<Box<TSoundDef>>,
    /// Remaining time (for the groups in the list, handled by `OnTick`).
    pub fade: u32,
    /// How many instances there are.
    pub instance_count: u32,
    /// How many sounds are playing.
    pub playing_count: u32,
    /// Current volume for each channel.
    pub volume: [u32; 2],
    /// Target volume for each channel.
    pub target: [u32; 2],
    pub last_start_volume: i32,
}

impl Default for TGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl TGroup {
    /// All fields start at zero, except the target, which starts at {1024, 1024}.
    pub fn new() -> Self {
        TGroup {
            center: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
            sum: Vector3 { x: K_ZERO, y: K_ZERO, z: K_ZERO },
            count: 0,
            visit_mark_1c: 0,
            radius: 0.0,
            instances: Vec::new(),
            playing: Vec::new(),
            fade: 0,
            instance_count: 0,
            playing_count: 0,
            volume: [0, 0],
            target: [1024, 1024],
            last_start_volume: 0,
        }
    }

    /// Removes every instance from the group.
    pub fn remove_all_instances(&mut self) -> bool {
        for _ in self.instances.drain(..) {
            self.instance_count = self.instance_count.wrapping_sub(1);
        }
        self.count = 0;
        true
    }

    /// Stops all sounds of the group.
    pub fn stop_all_sounds(&mut self) -> bool {
        let ss = gp_snd_sys();
        for s in self.playing.drain(..) {
            if let Some(ss) = &ss {
                ss.post_event_data(EV_STOP, s.handle, 0, 0, 0);
            }
            self.playing_count = self.playing_count.wrapping_sub(1);
        }
        true
    }

    /// Starts the given sound definition for this group.
    pub fn start(&mut self, def: Option<&TSoundDef>) -> bool {
        let Some(def) = def else { return false };
        if self.playing.iter().any(|p| p.id == def.id) {
            return true;
        }
        let mut copy = Box::new(*def);
        copy.handle = next_sound_handle();
        let (id, handle) = (copy.id, copy.handle);
        self.playing.push(copy);
        self.playing_count = self.playing_count.wrapping_add(1);
        let v = (self.volume[0].cast_signed()).wrapping_mul(self.volume[1].cast_signed()) / 1024;
        self.last_start_volume = v;
        post_start(id, handle, false, v.cast_unsigned());
        true
    }

    /// Stops the given sound definition for this group.
    pub fn stop(&mut self, def: Option<&TSoundDef>) -> bool {
        let Some(def) = def else { return false };
        if let Some(i) = self.playing.iter().position(|p| p.id == def.id) {
            let s = self.playing.remove(i);
            if let Some(ss) = gp_snd_sys() {
                ss.post_event_data(EV_STOP, s.handle, 0, 0, 0);
            }
            self.playing_count = self.playing_count.wrapping_sub(1);
        }
        true
    }

    /// Decides whether the sound plays, comparing the instance count as unsigned against the sound's range.
    pub fn handle_sound(&mut self, def: Option<&TSoundDef>) {
        let Some(d) = def else { return };
        if self.instance_count >= d.min && self.instance_count <= d.max {
            self.start(Some(d));
        } else {
            self.stop(Some(d));
        }
    }

    /// Converts the center to an integer by truncation; the posted event carries its low 32 bits.
    pub fn update_positions(&self) {
        let c = |f: f32| cvtt64(f).trunc::<u32>();
        for s in &self.playing {
            if let Some(ss) = gp_snd_sys() {
                ss.post_event_data(EV_POSITION, s.handle, c(self.center.x), c(self.center.y), c(self.center.z));
            }
        }
    }

    /// Adds a position to the group's center sum.
    pub fn center_add_position(&mut self, p: &Vector3) {
        if self.count == 0 {
            self.sum = *p;
        } else {
            self.sum.x += p.x;
            self.sum.y += p.y;
            self.sum.z += p.z;
        }
        self.count = self.count.wrapping_add(1);
        let inv = K_ONE / (self.count.cast_signed().to_f32_lossy());
        self.center.x = self.sum.x * inv;
        self.center.y = self.sum.y * inv;
        self.center.z = self.sum.z * inv;
    }

    /// Removes a position from the center sum. The average divides by the count from before the decrement, a known quirk kept deliberately.
    pub fn center_remove_position(&mut self, p: &Vector3) {
        if self.count == 0 {
            return;
        }
        self.sum.x -= p.x;
        self.sum.y -= p.y;
        self.sum.z -= p.z;
        let inv = K_ONE / (self.count.to_f32_lossy());
        self.center.x = self.sum.x * inv;
        self.center.y = self.sum.y * inv;
        self.center.z = inv * self.sum.z;
        self.count -= 1;
    }

    /// Removes the instance with the given id from the group.
    pub fn remove_instance(&mut self, id: u32) -> bool {
        let Some(i) = self.instances.iter().position(|x| x.id == id) else { return false };
        let pos = self.instances[i].pos;
        self.center_remove_position(&pos);
        self.instances.remove(i);
        self.instance_count = self.instance_count.wrapping_sub(1);
        true
    }

    /// Sets the volume for the given channel.
    pub fn set_volume(&mut self, channel: u32, vol: u32) -> i32 {
        self.volume[channel as usize] = vol;
        for s in &self.playing {
            if let Some(ss) = gp_snd_sys() {
                ss.post_event_data(EV_VOLUME, s.handle, vol, 0, 0);
            }
        }
        self.last_start_volume
    }
}

/// Posts a start event for the given id, handle and volume.
pub fn post_start(id: u32, handle: u32, _a3: bool, volume: u32) -> bool {
    let Some(ss) = gp_snd_sys() else { return false };
    ss.post_event_data(EV_START, id, handle, 0, 0);
    ss.post_event_data(EV_VOLUME, handle, volume, 0, 0);
    true
}

/// Layer (112 bytes). Dropping it deletes the sound definitions and groups it owns.
pub struct TLayer {
    /// A string.
    pub name: EngineString,
    /// Its ID number.
    pub id: u32,
    /// A list of the groups.
    pub groups: Vec<Box<TGroup>>,
    /// The number of groups.
    pub group_count: i32,
    /// Flags: 1 registers the layer's sound; 4 means no instances;
    /// 0x10 means Clear keeps the groups.
    pub flags: u32,
    /// A list of the sounds.
    pub sounds: Vec<Box<TSoundDef>>,
    /// Radius for new groups.
    pub radius: f32,
    /// How many instances there are.
    pub instance_count: i32,
}

impl TLayer {
    fn new(name: EngineString, id: u32, flags: u32, radius: f32) -> Self {
        TLayer { name, id, groups: Vec::new(), group_count: 0, flags, sounds: Vec::new(), radius, instance_count: 0 }
    }

    /// Unregisters all sounds of the layer.
    pub fn unregister_all_sounds(&mut self) -> bool {
        self.sounds.clear();
        true
    }

    /// Clears the layer.
    pub fn clear(&mut self) -> bool {
        let mut gi = 0;
        while gi < self.groups.len() {
            let g = &mut self.groups[gi];
            if self.flags & 0x10 == 0 {
                g.remove_all_instances();
                g.stop_all_sounds();
            } else if g.count != 0 {
                g.remove_all_instances();
                gi += 1;
                continue;
            } else {
                g.stop_all_sounds();
            }
            self.group_count = self.group_count.wrapping_sub(1);
            self.groups.remove(gi);
        }
        self.instance_count = 0;
        true
    }
}

/// Updates a group of a layer for the given sound definition.
fn update_layer_group(sounds: &[Box<TSoundDef>], def: Option<&TSoundDef>, g: &mut TGroup) {
    if def.is_some() {
        g.handle_sound(def);
    }
    for s in sounds {
        g.handle_sound(Some(s));
    }
    g.update_positions();
}

/// Deletes the group at index `gi`, but only when the sound system is present; the index then points to the next group.
fn delete_group(has_snd_sys: bool, layer: &mut TLayer, gi: usize) -> bool {
    if !has_snd_sys {
        return false;
    }
    layer.groups[gi].stop_all_sounds();
    layer.groups.remove(gi);
    layer.group_count = layer.group_count.wrapping_sub(1);
    true
}

/// Adds the instance to the group it belongs to in the layer.
fn add_instance_to_correct_group(
    layer: &mut TLayer,
    def: Option<&TSoundDef>,
    inst: Option<Box<TInstance>>,
    pos: &Vector3,
    create: bool,
) -> bool {
    let mut best: Option<usize> = None;
    let mut best_d = f32::MAX;
    for (i, g) in layer.groups.iter().enumerate() {
        let d = distance(pos, &g.center);
        if !(d > g.radius) {
            let m = if d < best_d { d } else { best_d };
            if best_d > d {
                best = Some(i);
            }
            best_d = m;
        }
    }
    if !create {
        return false;
    }
    let gi = if let Some(i) = best {
        i
    } else {
        let mut g = Box::new(TGroup::new());
        g.radius = layer.radius;
        g.center = *pos;
        layer.groups.push(g);
        layer.group_count = layer.group_count.wrapping_add(1);
        layer.groups.len() - 1
    };
    let flags = layer.flags;
    let TLayer { groups, sounds, .. } = layer;
    let g = &mut groups[gi];
    if flags & 4 == 0 {
        if let Some(inst) = inst {
            g.instances.push(inst);
        }
        g.instance_count = g.instance_count.wrapping_add(1);
    }
    g.center_add_position(pos);
    g.visit_mark_1c = g.visit_mark_1c.wrapping_add(1);
    update_layer_group(sounds, def, g);
    true
}

/// Computes the averaged positions of distributed groups within a rect. On the bins path, output is written at each bin's index, leaving gaps, rather than at a running count index.
fn get_distributed_avg(
    bins: &mut Vec<SortingBin>,
    layer: &TLayer,
    r: &GridRect<f32>,
    out: &mut [Vector3],
    count: &mut i32,
    instances: &mut i32,
    clip: bool,
) -> bool {
    let groups = layer.group_count;
    if groups == 0 {
        *count = 0;
        *instances = 0;
        return false;
    }
    *instances = layer.instance_count;
    if groups <= *count {
        *count = 0;
        for g in &layer.groups {
            let c = &g.center;
            if !clip || (c.x >= r.x1 && c.z >= r.y1 && r.x2 >= c.x && r.y2 >= c.z) {
                out[(*count).wrap::<usize>()] = *c;
                *count += 1;
            }
        }
        return true;
    }
    let n = cvtt(((*count).to_f32_lossy()).sqrt());
    let width = r.x2 - r.x1;
    let height = r.y2 - r.y1;
    let nbins = n.wrapping_mul(n);
    if nbins.cast_unsigned() as usize > bins.len() {
        bins.resize(nbins.cast_unsigned() as usize, SortingBin::default());
    }
    for b in bins.iter_mut().take(nbins.max(0).wrap::<usize>()) {
        *b = SortingBin::default();
    }
    let nf = n.to_f32_lossy();
    let cell_w = cvtt(width / nf).to_f32_lossy();
    let cell_h = cvtt(height / nf).to_f32_lossy();
    for g in &layer.groups {
        let c = &g.center;
        if clip && !(r.y2 >= c.z && c.x >= r.x1 && c.z >= r.y1 && r.x2 >= c.x) {
            continue;
        }
        let idx = cvtt((c.x - r.x1) / cell_w).wrapping_add(cvtt((c.z - r.y1) / cell_h).wrapping_mul(n));
        // Unlike the original game, a negative index does not write before the start of the list.
        if idx < nbins && idx >= 0 {
            let b = &mut bins[idx.wrap::<usize>()];
            b.sum[0] += c.x;
            b.sum[1] += c.y;
            b.sum[2] += c.z;
            b.count += 1;
        }
    }
    *count = 0;
    for i in 0..nbins.max(0).wrap::<usize>() {
        let b = bins[i];
        if b.count != 0 {
            let inv = K_ONE / (b.count.to_f32_lossy());
            out[i] = Vector3 { x: b.sum[0] * inv, y: b.sum[1] * inv, z: inv * b.sum[2] };
            *count += 1;
        }
    }
    true
}

/// State kept behind the critical sections.
struct State {
    /// The sound system, if any.
    snd_sys: Option<Rc<dyn SndSysInterface>>,
    /// The sound manager, if any.
    snd_mgr: Option<Rc<dyn SndMgrInterface>>,
    inited: bool,
    /// A timer.
    timer: Timer,
    /// The time of the last `OnTick`.
    last_tick: u32,
    /// A list of the layers.
    // Each layer keeps a fixed address while the list changes (the original's list of pointers).
    #[allow(clippy::vec_box)]
    layers: Vec<Box<TLayer>>,
    /// A list of groups going out, which `OnTick` stops at the end of the time.
    fading: Vec<Option<Box<TGroup>>>,
    /// A list of sorting bins.
    bins: Vec<SortingBin>,
}

/// Dropping the manager releases the vector, the lists and the two services through the drop of its fields.
pub struct AudioScapeManager {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<AudioScapeManager>,
    service_id: Cell<u32>,
    running: Cell<bool>,
    st: RefCell<State>,
}

impl AudioScapeManager {
    /// The constructor leaves out four float fields (`k_zero`) and a list of sound handles, since this type does not use them.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| AudioScapeManager {
            me: me.clone(),
            service_id: Cell::new(DEFAULT_SERVICE_ID),
            running: Cell::new(false),
            st: RefCell::new(State {
                snd_sys: None,
                snd_mgr: None,
                inited: false,
                timer: Timer::new(),
                last_tick: 0,
                layers: Vec::new(),
                fading: Vec::new(),
                bins: Vec::new(),
            }),
        })
    }

    pub fn create() -> Rc<Self> {
        Self::new()
    }

    fn me_service(&self) -> Option<ServiceRef> {
        self.me.upgrade().map(|m| m as ServiceRef)
    }

    /// The layer with the ID (read for tests and debugging).
    pub fn with_layer<R>(&self, id: u32, f: impl FnOnce(Option<&TLayer>) -> R) -> R {
        let st = self.st.borrow();
        f(st.layers.iter().find(|l| l.id == id).map(|l| &**l))
    }

    /// Groups leaving. In the original game, nothing in this class inserts them.
    pub fn push_fading_group(&self, g: Option<Box<TGroup>>) {
        self.st.borrow_mut().fading.push(g);
    }

    /// Test only: sets `snd_sys` without going through Init.
    pub fn set_member_snd_sys(&self, ss: Option<Rc<dyn SndSysInterface>>) {
        self.st.borrow_mut().snd_sys = ss;
    }
}

impl State {
    fn clear_layer(&mut self, id: u32) -> bool {
        match self.layers.iter_mut().find(|l| l.id == id) {
            Some(l) => {
                l.clear();
                true
            }
            None => false,
        }
    }

    fn register_layer_sound(
        &mut self,
        layer: u32,
        id: u32,
        flag_loop: bool,
        key: i32,
        min_gap: i32,
        max_gap: i32,
    ) -> bool {
        let Some(l) = self.layers.iter_mut().find(|l| l.id == layer) else { return false };
        if l.sounds.iter().any(|s| s.id == id) {
            return false;
        }
        l.sounds.push(Box::new(TSoundDef {
            min: min_gap.cast_unsigned(),
            max: max_gap.cast_unsigned(),
            key,
            id,
            flag: flag_loop,
            volume: 50.0,
            handle: 0,
        }));
        true
    }

    fn create_layer(&mut self, name: &EngineString, id: u32, flags: u32, radius: f32) -> bool {
        if self.layers.iter().any(|l| l.id == id) {
            return false;
        }
        self.layers.push(Box::new(TLayer::new(copy_string(name), id, flags, radius)));
        if flags & 1 != 0 {
            self.register_layer_sound(id, id, false, 0, 1, 0x7fffffff);
        }
        true
    }

    fn insert_instance_group(
        &mut self,
        layer: u32,
        sound: u32,
        keep: bool,
        inst: u32,
        pos: &Vector3,
        radius: f32,
    ) -> bool {
        if let Some(l) = self.layers.iter_mut().find(|l| l.id == layer) {
            // l120: {1, 0x7fffffff, 0, sound, a4, radius}
            let def = TSoundDef { min: 1, max: 0x7fffffff, key: 0, id: sound, flag: keep, volume: radius, handle: 0 };
            let new_inst = if l.flags & 4 == 0 {
                if l.groups.iter().any(|g| g.instances.iter().any(|i| i.id == inst)) {
                    return false;
                }
                Some(Box::new(TInstance { id: inst, pos: *pos }))
            } else {
                None
            };
            if !add_instance_to_correct_group(l, if sound == 0 { None } else { Some(&def) }, new_inst, pos, true) {
                return false;
            }
            l.instance_count = l.instance_count.wrapping_add(1);
            return true;
        }
        // Without the layer: `create_layer` gets the name "nameless", the layer, 1 and 50.0, and
        // the insert call with four arguments, which forwards (layer, 0, false, inst, pos, radius).
        if !self.create_layer(&EngineString::from("nameless"), layer, 1, 50.0) {
            return false;
        }
        self.insert_instance_group(layer, 0, false, inst, pos, radius)
    }
}

impl Object for AudioScapeManager {
    // Interface queries return the manager as the game audio scape manager interface, as the system service (its IID aliases `Service`, held as `Rc<dyn Service>`), and as the base unknown interface; each successful query adds a reference.
    // AddRef and Release are the defaults: the Rc counts references, and a release that leaves fewer than 2 triggers the destructor, here the Rc's drop.
    framework::interfaces! { AudioScapeManager {
        dyn AudioScapeManagerInterface,
        id <dyn framework::system_service::SystemServiceInterface as framework::object::InterfaceId>::IID => |o| Rc::clone(o) as framework::DynObj,
        dyn Object,
    } }
}

impl Service for AudioScapeManager {
    fn service_id(&self) -> u32 {
        AudioScapeManagerInterface::get_service_id(self).cast_unsigned()
    }
    fn set_service_id(&self, id: u32) {
        AudioScapeManagerInterface::set_service_id(self, id);
    }
    fn service_priority(&self) -> i32 {
        AudioScapeManagerInterface::get_service_priority(self)
    }
    /// Returns 0 as the service tick priority.
    fn service_tick_priority(&self) -> i32 {
        0
    }
    fn is_service_running(&self) -> bool {
        AudioScapeManagerInterface::is_service_running(self)
    }
    fn set_service_running(&self, running: bool) {
        AudioScapeManagerInterface::set_service_running(self, running);
    }
    fn init(&self) -> bool {
        AudioScapeManagerInterface::init(self)
    }
    fn shutdown(&self) -> bool {
        AudioScapeManagerInterface::shutdown(self)
    }
    fn on_tick(&self, n: u32) -> bool {
        AudioScapeManagerInterface::on_tick(self, n)
    }
    fn on_idle(&self, n: u32) -> bool {
        AudioScapeManagerInterface::on_idle(self, n)
    }
    fn is_busy(&self) -> bool {
        self.st.try_borrow_mut().is_err()
    }
}

impl AudioScapeManagerInterface for AudioScapeManager {
    fn init(&self) -> bool {
        if self.st.borrow().inited {
            return true;
        }
        if ctx().try_fw().is_none() {
            return false;
        }
        // SysServPtr<SndSysInterface, 274757586, 600755104>: GetSystemService(0x23cecba0).
        let Some(ss) = crate::services::snd_sys::<dyn SndSysInterface>() else {
            return false;
        };
        self.st.borrow_mut().snd_sys = Some(ss.clone());
        set_gp_snd_sys(Some(ss));
        if ctx().try_fw().is_none() {
            return false;
        }
        // SysServPtr<SndMgrInterface, 989354935, 452484091>.
        let Some(sm) = crate::services::snd_mgr::<dyn SndMgrInterface>() else {
            return false;
        };
        self.st.borrow_mut().snd_mgr = Some(sm);
        let Some(fw) = ctx().try_fw() else { return false };
        // Adding the service to the framework puts it in its lists and in its ID map, the map that lookups read; the fire handler's Init relies on this.
        if let (Some(me), Some(unknown)) = (self.me_service(), self.me.upgrade()) {
            ctx().add_system_service(&fw, me.clone(), unknown as Rc<dyn Object>);
            fw.add_to_tick(me);
        }
        let mut st = self.st.borrow_mut();
        st.timer.start();
        st.inited = true;
        true
    }

    fn shutdown(&self) -> bool {
        if !self.st.borrow().inited {
            return true;
        }
        loop {
            let first = self.st.borrow().layers.first().map(|l| l.id);
            let Some(id) = first else { break };
            self.destroy_layer(id);
        }
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me_service()) {
            fw.remove_from_tick(&me);
            fw.remove_system_service(&me);
        }
        let (ss, sm) = {
            let mut st = self.st.borrow_mut();
            (st.snd_sys.take(), st.snd_mgr.take())
        };
        drop((ss, sm));
        set_gp_snd_sys(None);
        self.st.borrow_mut().inited = false;
        true
    }

    fn create_layer(&self, name: &EngineString, layer_id: u32, min_value: u32, radius: f32) -> bool {
        self.st.borrow_mut().create_layer(name, layer_id, min_value, radius)
    }

    /// Known quirk, kept as-is: destroying a layer zeroes the flags of every layer it visits, not only the one sought.
    fn destroy_layer(&self, layer_id: u32) -> bool {
        let mut st = self.st.borrow_mut();
        let mut li = 0;
        while li < st.layers.len() {
            st.layers[li].flags = 0;
            if st.layers[li].id == layer_id {
                if !st.clear_layer(layer_id) {
                    return false;
                }
                st.layers[li].unregister_all_sounds();
                st.layers.remove(li);
                return true;
            }
            li += 1;
        }
        false
    }

    fn clear_layer(&self, layer_id: u32) -> bool {
        self.st.borrow_mut().clear_layer(layer_id)
    }

    /// Without the sound system and with `keep` false, `DeleteGroup` fails and the iterator does not advance, so the loop never terminates; this behaviour is kept.
    fn clear_all_layers(&self, flag_mask: u32, keep: bool) -> bool {
        let mut st = self.st.borrow_mut();
        let has = st.snd_sys.is_some();
        for l in &mut st.layers {
            if l.flags & flag_mask != flag_mask {
                continue;
            }
            let mut gi = 0;
            while gi < l.groups.len() {
                l.groups[gi].remove_all_instances();
                if keep {
                    gi += 1;
                } else {
                    delete_group(has, l, gi);
                }
            }
        }
        true
    }

    /// Marks the groups of layer `a0` that have already become temporary groups; the mark persists afterwards.
    fn get_distributed_group_positions_avg_intersected(
        &self,
        layer_id: u32,
        other_layer_id: u32,
        out_rect: &mut GridRect<f32>,
        out_positions: &mut [Vector3],
        out_count: &mut i32,
        out_instance_count: &mut i32,
        include_temporary: bool,
    ) -> bool {
        let mut st = self.st.borrow_mut();
        let State { layers, bins, .. } = &mut *st;
        let Some(i12) = layers.iter().position(|l| l.id == layer_id) else {
            *out_count = 0;
            return false;
        };
        let Some(i17) = layers.iter().position(|l| l.id == other_layer_id) else {
            *out_count = 0;
            return false;
        };
        let mut tmp = TLayer::new(EngineString::new(), 0, 0, layers[i12].radius);
        for g in &mut layers[i12].groups {
            g.visit_mark_1c = 0;
        }
        let mut left = layers[i12].group_count;
        if left != 0 {
            let r17 = layers[i17].radius;
            let r12 = layers[i12].radius;
            let others: Vec<Vector3> = layers[i17].groups.iter().map(|g| g.center).collect();
            'outer: for c30 in &others {
                for g33 in &mut layers[i12].groups {
                    if g33.visit_mark_1c == 0 {
                        let d = distance(c30, &g33.center);
                        if r12 + r17 > d {
                            let mut g = Box::new(TGroup::new());
                            g.radius = tmp.radius;
                            g.center = g33.center;
                            tmp.groups.push(g);
                            tmp.instance_count = tmp.instance_count.wrapping_add(1);
                            tmp.group_count = tmp.group_count.wrapping_add(1);
                            g33.visit_mark_1c = g33.visit_mark_1c.wrapping_add(1);
                            left = left.wrapping_sub(1);
                        }
                    }
                    if left == 0 {
                        break 'outer;
                    }
                }
            }
        }
        let r =
            get_distributed_avg(bins, &tmp, out_rect, out_positions, out_count, out_instance_count, include_temporary);
        tmp.clear();
        r
    }

    fn get_distributed_group_positions_avg(
        &self,
        layer_id: u32,
        out_rect: &mut GridRect<f32>,
        out_positions: &mut [Vector3],
        out_count: &mut i32,
        out_instance_count: &mut i32,
        include_temporary: bool,
    ) -> bool {
        let mut st = self.st.borrow_mut();
        let State { layers, bins, .. } = &mut *st;
        let Some(l) = layers.iter().find(|l| l.id == layer_id) else {
            *out_count = 0;
            return false;
        };
        get_distributed_avg(bins, l, out_rect, out_positions, out_count, out_instance_count, include_temporary)
    }

    fn get_group_positions(
        &self,
        layer_id: u32,
        out_positions: &mut [Vector3],
        out_count: &mut i32,
        out_instance_count: &mut i32,
    ) -> bool {
        let st = self.st.borrow();
        let Some(l) = st.layers.iter().find(|l| l.id == layer_id) else { return false };
        let n = l.group_count;
        if n > *out_count {
            return false;
        }
        *out_count = n;
        *out_instance_count = l.instance_count;
        for (out, g) in out_positions.iter_mut().zip(l.groups.iter()).take(n.max(0).wrap::<usize>()) {
            *out = g.center;
        }
        true
    }

    /// Delegates to the group insert with a group ID of 0 and the group flag cleared, passing the remaining arguments through.
    fn insert_instance(&self, layer_id: u32, instance_id: u32, pos: &Vector3, radius: f32) -> bool {
        self.insert_instance_group(layer_id, 0, false, instance_id, pos, radius)
    }

    fn insert_instance_group(
        &self,
        layer_id: u32,
        group_id: u32,
        keep: bool,
        instance_id: u32,
        pos: &Vector3,
        radius: f32,
    ) -> bool {
        self.st.borrow_mut().insert_instance_group(layer_id, group_id, keep, instance_id, pos, radius)
    }

    fn remove_instance(&self, layer_id: u32, instance_id: u32) -> bool {
        let mut st = self.st.borrow_mut();
        let has = st.snd_sys.is_some();
        for l in &mut st.layers {
            if l.id != layer_id {
                continue;
            }
            for gi in 0..l.groups.len() {
                if l.groups[gi].remove_instance(instance_id) {
                    l.instance_count = l.instance_count.wrapping_sub(1);
                    let TLayer { groups, sounds, .. } = &mut **l;
                    update_layer_group(sounds, None, &mut groups[gi]);
                    if l.groups[gi].instances.is_empty() {
                        delete_group(has, l, gi);
                    }
                    return true;
                }
            }
        }
        false
    }

    /// Searches all layers for the instance; the layer ID is ignored.
    /// When the instance leaves the radius it is removed from its list without calling `CenterRemovePosition`, so the centre keeps it (a kept quirk), and it joins the nearest group.
    fn update_instance(&self, _a0: u32, instance_id: u32, pos: &Vector3, radius: f32) -> bool {
        let mut st = self.st.borrow_mut();
        let has = st.snd_sys.is_some();
        for l in &mut st.layers {
            for gi in 0..l.groups.len() {
                let Some(ii) = l.groups[gi].instances.iter().position(|i| i.id == instance_id) else { continue };
                let TLayer { groups, sounds, .. } = &mut **l;
                let g = &mut groups[gi];
                let old = g.instances[ii].pos;
                g.center_remove_position(&old);
                g.center_add_position(pos);
                g.instances[ii].pos = *pos;
                update_layer_group(sounds, None, g);
                let d = distance(pos, &g.center);
                let reach = radius + g.radius;
                if !(reach >= d) {
                    let inst = g.instances.remove(ii);
                    g.instance_count = g.instance_count.wrapping_sub(1);
                    if g.instances.is_empty() {
                        delete_group(has, l, gi);
                    }
                    return add_instance_to_correct_group(l, None, Some(inst), pos, true);
                }
                return true;
            }
        }
        true
    }

    fn register_layer_sound(
        &self,
        layer_id: u32,
        sound_id: u32,
        looping: bool,
        min_value: i32,
        min_distance: i32,
        max_distance: i32,
    ) -> bool {
        self.st.borrow_mut().register_layer_sound(layer_id, sound_id, looping, min_value, min_distance, max_distance)
    }

    fn unregister_layer_sound(&self, layer_id: u32, sound_id: u32) -> bool {
        let mut st = self.st.borrow_mut();
        let Some(l) = st.layers.iter_mut().find(|l| l.id == layer_id) else { return false };
        match l.sounds.iter().position(|s| s.id == sound_id) {
            Some(i) => {
                l.sounds.remove(i);
                true
            }
            None => false,
        }
    }

    /// Returns true when a message is supplied (non-null).
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        message.is_some()
    }

    /// Returns the stored service ID.
    fn get_service_id(&self) -> i32 {
        self.service_id.get().cast_signed()
    }

    /// Stores the service ID.
    fn set_service_id(&self, new_service_id: u32) {
        self.service_id.set(new_service_id);
    }

    /// Returns the service priority constant `0x80000000`.
    fn get_service_priority(&self) -> i32 {
        i32::MIN
    }

    /// Returns the stored running flag.
    fn is_service_running(&self) -> bool {
        self.running.get()
    }

    /// Stores the running flag.
    fn set_service_running(&self, running_flag: bool) {
        self.running.set(running_flag);
    }

    /// Does no idle work; returns 0.
    fn on_idle(&self, _a0: u32) -> bool {
        false
    }

    /// Counts down the time of groups that are leaving, and moves each channel's volume toward its target by one seventh of the difference per tick.
    /// When the difference is within -6..6, the whole difference is applied at once.
    fn on_tick(&self, _a0: u32) -> bool {
        let mut st = self.st.borrow_mut();
        let now = st.timer.get_elapsed_time();
        let last = st.last_tick;
        st.last_tick = now;
        let delta = now.wrapping_sub(last);
        let mut i = 0;
        while i < st.fading.len() {
            let Some(g) = st.fading[i].as_mut() else { return false };
            let t = g.fade;
            let nt = t - delta.min(t);
            g.fade = nt;
            if nt == 0 {
                g.stop_all_sounds();
                st.fading.remove(i);
            } else {
                i += 1;
            }
        }
        for l in &mut st.layers {
            for g in &mut l.groups {
                if g.volume[0] != g.target[0] || g.volume[1] != g.target[1] {
                    for ch in 0..2u32 {
                        let cur = g.volume[ch as usize];
                        let d = g.target[ch as usize].wrapping_sub(cur);
                        let step = if d.wrapping_add(6) < 13 { d } else { ((d.cast_signed()) / 7).cast_unsigned() };
                        if step != 0 {
                            g.set_volume(ch, step.wrapping_add(cur));
                        }
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
