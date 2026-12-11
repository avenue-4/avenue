//! Hit bytecode VM for a sound track (`HitTrackPlayer`).
//! State:
//! - `sets`: 10 property-set slots read in order by `get_register_val`: [0] the track's local registers, [1] the track definition, [2..] the definition's parents (property -11757634, {0x0B8D821A, 0xFC45CAF7, id}). Writes always go to [0] (and to dependent tracks, see `set_register_val`).
//! - Program counter, start, mark, base of the data block, the call stack (`push_front/pop_front`), wait (ms), note ticks (`HandleTimerCallback` calls left before the patch is stopped), running, paused, condition flags zero/equal, greater and less, the patch (register set and sound) and its id, the target, the sem, the dependent sounds ("sources"), the source id set, the hit lists (definition's and current), and the completion notification.
//!   `DoCommand` executes one instruction (`opcode = *pc++ - 1`, a 97-entry jump table, see [`super::opcodes`]). `HandleTimerCallback` runs instructions while running, not paused and not waiting.
//!   Lifetime: AddRef/Release the track does on itself are modelled by `self_refs` (strong references the track holds on itself). `PlayPause` takes one while running, Kill takes a temporary one, and the opcodes that end the track drop them.
//!   Opcodes are named by their byte value (the jump-table case is byte − 1).
//!   Where a NULL would be dereferenced, the operation is skipped:
//! - no local register set before `SetTrackDef`;
//! - bytes 35..38 (hit-list add/remove/clear/criterion) without a hit list, and bytes 91/92 (`set_patch_reg` / `play_patch`) without a patch;
//! - a NULL pc after a call to a missing entry point (decodes as byte 0, an illegal instruction);
//! - `NoteOn` after `UpdatePatch` dropped the patch (patch set to 0 or to a missing sample releases the register set and sound): returns false;
//! - byte 69 (`seq_fade`) uses the result of an interface lookup for 0xBB1BE367 on the group's sound unchecked: without it, the code goes on to `SetSequenceGroupSnd`;
//! - register set present but patch sound NULL: Kill, Stop, byte 11 (`wait_note`), the note-tick end of `HandleTimerCallback` and `UpdatePitch` skip the sound call;
//! - missing services.
//!   Division by zero (byte 18) yields 0 instead of a floating-point trap. The channel member is never used and not created. Slots past the 10th of the parent chain are not written.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, VecDeque};
use std::rc::{Rc, Weak};

use persist::ResourceKey;

use crate::com::{self, Object, thin};
use crate::gzsound::mgr::SndMgrImpl;
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::*;
use crate::property_set::PropertySet;
use crate::resources;

use super::any;
use super::channel::cvtt_f32_i32;
use super::data_block::CodePtr;
use super::hit_list::HitList;
use super::hitman::HitMan;
use super::regs::{self, map_legacy};
use super::resource::{self as res, PersistResource};
use super::sem::HitSemInterface;

thread_local! {
    /// g_lNumSoundObjects (live cHitTrackPlayer objects).
    static NUM_SOUND_OBJECTS: Cell<i64> = const { Cell::new(0) };
}

/// `g_lNumSoundObjects`.
pub fn num_sound_objects() -> i64 {
    NUM_SOUND_OBJECTS.with(std::cell::Cell::get)
}

/// Number of property-set slots (vector resized to 10 in the constructor).
pub const NUM_SET_SLOTS: usize = 10;
/// Register operands >= this raise "Illegal Register Id" and become 1.
pub const NUM_LOCAL_REGISTERS: u8 = 75;
/// `HandleTimerCallback` raises the infinite-loop error after an instruction
/// when this many were already executed in the same call.
pub const MAX_INSTRUCTIONS_WITHOUT_WAIT: u32 = 101;
/// Backstop for a flow-error handler that does not stop the track: past the limit above the
/// error is raised after every further instruction, and a track still running without a wait
/// after this many instructions in one call is ended (it would otherwise never return).
pub const INSTRUCTION_HARD_CAP: u32 = 10_000;

/// Plain-data state of [`HitTrackPlayer`]: the scalar, flag, timer and position fields that are not shared handles.
#[derive(Clone)]
struct HitTrackPlayerState {
    /// f40
    name: String,
    /// `GetID` / `SetID`.
    id: u32,
    /// f7c: Load count.
    load_count: i32,
    /// Time to wait, in milliseconds.
    wait: i32,
    /// Tick count for each note.
    note_ticks: i32,
    /// f94
    running: bool,
    /// f98
    paused: bool,
    /// fa0: id of the current patch.
    patch_id: i32,
    /// f130 / f131 / f132
    flag_zero: bool,
    flag_greater: bool,
    flag_less: bool,
    /// f160
    source_ids: BTreeSet<u32>,
    error_condition: bool,
    /// f200: kill once the fade ends (Stop with a fade-out time).
    kill_when_fade_done: bool,
}

impl HitTrackPlayerState {
    fn new() -> Self {
        Self {
            name: String::new(),
            id: 0,
            load_count: 0,
            wait: 0,
            note_ticks: 0,
            running: false,
            paused: false,
            patch_id: 0,
            flag_zero: false,
            flag_greater: false,
            flag_less: false,
            source_ids: BTreeSet::new(),
            error_condition: false,
            kill_when_fade_done: false,
        }
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<HitTrackPlayerState>;
};

pub struct HitTrackPlayer {
    /// Plain-data state (scalars, flags, timers, positions).
    st: RefCell<HitTrackPlayerState>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): the track hands
    /// itself out from inside its VM (its `AddRef` on itself, Register/
    /// `UnregisterTarget`, `HandleTrackFlowError`), which runs from Update, Kill
    /// and Pause, interface methods the sound system calls through `&dyn`.
    me: Weak<HitTrackPlayer>,
    self_refs: RefCell<Vec<Rc<HitTrackPlayer>>>,
    /// fa8
    base: RefCell<Option<Rc<[u8]>>>,
    /// fb0
    pc: RefCell<Option<CodePtr>>,
    /// fb8
    start: RefCell<Option<CodePtr>>,
    /// fc0
    mark: RefCell<Option<CodePtr>>,
    /// fc8
    call_stack: RefCell<VecDeque<CodePtr>>,
    /// fe0 / fe8
    patch_regs: RefCell<Option<Rc<dyn SndRegisterSet>>>,
    patch_snd: RefCell<Option<Rc<dyn SndInterface>>>,
    /// ff0
    target: RefCell<Option<Rc<dyn SndRegisterSet>>>,
    /// ff8
    sem: RefCell<Option<Rc<dyn HitSemInterface>>>,
    /// f100 / f108 / f110 (taken in the constructor)
    hm: Option<Rc<HitMan>>,
    sys: Option<Rc<SndSys>>,
    mgr: Option<Rc<SndMgrImpl>>,
    /// f118
    sources: RefCell<Vec<Rc<dyn SndInterface>>>,
    /// f138
    sets: RefCell<Vec<Option<Rc<PropertySet>>>>,
    /// f150 / f158
    def_hit_list: RefCell<Option<Rc<HitList>>>,
    hit_list: RefCell<Option<Rc<HitList>>>,
    /// f178
    completion: RefCell<Option<Rc<dyn SndCompletionFunctionObject>>>,
    /// cHitResource<cHitTrackPlayer>: the resource key (f210..f218).
    resource_key: Option<Cell<ResourceKey>>,
}

/// One executed instruction (for tests / tracing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepInfo {
    pub offset: usize,
    pub opcode: u8,
}

impl HitTrackPlayer {
    /// `new cHitTrackPlayer` (`cHitMan::CreateTrackPlayer`, `CreatecHitTrackPlayer`).
    pub fn new() -> Rc<Self> {
        Self::build(None)
    }

    /// cHitResource<cHitTrackPlayer> (cHitResourceFactory, type 0xA3CD96CF).
    pub fn new_resource(key: ResourceKey) -> Rc<Self> {
        Self::build(Some(key))
    }

    fn build(key: Option<ResourceKey>) -> Rc<Self> {
        NUM_SOUND_OBJECTS.with(|n| n.set(n.get() + 1));
        Rc::new_cyclic(|me| HitTrackPlayer {
            me: me.clone(),
            self_refs: RefCell::new(Vec::new()),
            st: RefCell::new(HitTrackPlayerState::new()),
            base: RefCell::new(None),
            pc: RefCell::new(None),
            start: RefCell::new(None),
            mark: RefCell::new(None),
            call_stack: RefCell::new(VecDeque::new()),
            patch_regs: RefCell::new(None),
            patch_snd: RefCell::new(None),
            target: RefCell::new(None),
            sem: RefCell::new(None),
            hm: super::hm(),
            sys: com::snd_sys(),
            mgr: com::snd_mgr(),
            sources: RefCell::new(Vec::new()),
            sets: RefCell::new(vec![None; NUM_SET_SLOTS]),
            def_hit_list: RefCell::new(None),
            hit_list: RefCell::new(None),
            completion: RefCell::new(None),
            resource_key: key.map(Cell::new),
        })
    }

    pub fn me(&self) -> Rc<HitTrackPlayer> {
        self.me.upgrade().expect("HitTrackPlayer alive")
    }

    /// `AddRef` done by the track on itself.
    fn add_ref(&self) {
        if let Some(m) = self.me.upgrade() {
            self.self_refs.borrow_mut().push(m);
        }
    }

    /// Release of a reference the track took on itself.
    fn release(&self) {
        let r = self.self_refs.borrow_mut().pop();
        drop(r);
    }

    /// `AsSnd`.
    pub fn as_snd(&self) -> Rc<dyn SndInterface> {
        self.me() as Rc<dyn SndInterface>
    }

    /// `AsSndRegisterSet`.
    pub fn as_register_set(&self) -> Rc<dyn SndRegisterSet> {
        self.me() as Rc<dyn SndRegisterSet>
    }

    fn snd_addr(&self) -> usize {
        self.me.as_ptr().cast::<u8>() as usize
    }

    /// `HM()->HandleTrackFlowError(this`, msg).
    fn flow_error(&self, msg: &str) {
        if let Some(hm) = super::hm() {
            hm.handle_track_flow_error(&self.me(), msg);
        }
    }

    // -- state accessors (diagnostics / tests) ------------------------------

    pub fn is_running(&self) -> bool {
        self.st.borrow().running
    }
    pub fn wait_ms(&self) -> i32 {
        self.st.borrow().wait
    }
    pub fn note_ticks(&self) -> i32 {
        self.st.borrow().note_ticks
    }
    pub fn flags(&self) -> (bool, bool, bool) {
        (self.st.borrow().flag_zero, self.st.borrow().flag_greater, self.st.borrow().flag_less)
    }
    /// Offset of pc in its data block.
    pub fn pc_offset(&self) -> Option<usize> {
        self.pc.borrow().as_ref().map(|p| p.pos)
    }
    /// The patch sound. The `RefCell` borrow ends before this returns, so callers may stop, kill or
    /// play it even when that re-enters the track.
    pub fn patch_sound(&self) -> Option<Rc<dyn SndInterface>> {
        self.patch_snd.borrow().clone()
    }
    pub fn patch_register_set(&self) -> Option<Rc<dyn SndRegisterSet>> {
        self.patch_regs.borrow().clone()
    }
    pub fn sources(&self) -> Vec<Rc<dyn SndInterface>> {
        self.sources.borrow().clone()
    }
    pub fn call_depth(&self) -> usize {
        self.call_stack.borrow().len()
    }
    pub fn current_hit_list(&self) -> Option<Rc<HitList>> {
        self.hit_list.borrow().clone()
    }
    pub fn self_ref_count(&self) -> usize {
        self.self_refs.borrow().len()
    }
    pub fn property_set_slot(&self, i: usize) -> Option<Rc<PropertySet>> {
        self.sets.borrow().get(i).cloned().flatten()
    }

    /// Points the VM at `data` (tests): base = data, pc = start = mark = pos.
    pub fn set_code(&self, code: Rc<[u8]>, pos: usize) {
        *self.base.borrow_mut() = Some(code.clone());
        let p = CodePtr::new(code, pos);
        *self.pc.borrow_mut() = Some(p.clone());
        *self.start.borrow_mut() = Some(p.clone());
        *self.mark.borrow_mut() = Some(p);
    }

    /// Makes the track run without `PlayPause` (tests): running + self ref.
    pub fn set_running_for_test(&self, b: bool) {
        if b && !self.st.borrow().running {
            self.st.borrow_mut().running = true;
            self.add_ref();
        } else if !b && self.st.borrow().running {
            self.st.borrow_mut().running = false;
            self.release();
        }
    }

    fn local_set(&self) -> Option<Rc<PropertySet>> {
        self.sets.borrow()[0].clone()
    }

    fn slots(&self) -> Vec<Option<Rc<PropertySet>>> {
        self.sets.borrow().clone()
    }

    // -- bytecode fetch ----------------------------------------------------

    fn fetch_u8(&self) -> u8 {
        let mut pc = self.pc.borrow_mut();
        match pc.as_mut() {
            Some(p) => {
                let b = p.byte(0);
                p.pos = p.pos.wrapping_add(1);
                b
            }
            None => 0,
        }
    }

    fn fetch_i32(&self) -> i32 {
        let mut pc = self.pc.borrow_mut();
        match pc.as_mut() {
            Some(p) => {
                let v = p.i32_at(0);
                p.pos = p.pos.wrapping_add(4);
                v
            }
            None => 0,
        }
    }

    /// A register operand: `>= 75` raises "Illegal Register Id" and is
    /// replaced by 1 (the error is raised before the next operand is read,
    /// so after a Kill by the error handler the next operand comes from the
    /// reset pc, as in the original).
    fn reg_operand(&self) -> i32 {
        let b = self.fetch_u8();
        if b >= NUM_LOCAL_REGISTERS {
            self.flow_error("Illegal Register Id");
            return 1;
        }
        i32::from(b)
    }

    /// A register operand that is checked but neither replaced nor used
    /// (second operand of opcodes 72 and 89).
    fn reg_operand_unused(&self) {
        let b = self.fetch_u8();
        if b >= NUM_LOCAL_REGISTERS {
            self.flow_error("Illegal Register Id");
        }
    }

    fn pc_add(&self, delta: isize) {
        if let Some(p) = self.pc.borrow_mut().as_mut() {
            p.pos = p.pos.wrapping_add_signed(delta);
        }
    }

    /// `fb0 = fa8 + offset`.
    fn jump(&self, offset: i32) {
        let base = self.base.borrow().clone();
        *self.pc.borrow_mut() = base.map(|b| CodePtr::new(b, offset.cast_unsigned() as usize));
    }

    fn set_wait(&self, ms: i32) {
        self.st.borrow_mut().wait = ms;
    }

    // -- DoCommand ------------------------------------------------------------

    /// Executes one instruction.
    pub fn do_command(&self) -> bool {
        let op_pos = self.pc.borrow().clone();
        let opbyte = self.fetch_u8();
        let op = opbyte.wrapping_sub(1);
        match op {
            // greater: reg[a] = reg[a] > reg[b]
            21 | 39 => {
                let a = self.reg_operand();
                let b = self.reg_operand();
                let v = i32::from(self.get_register_val(a) > self.get_register_val(b));
                self.set_register_val(a, v, false);
            }
            // kTrackCmdSet: reg[a] = reg[b]
            5 | 73 => {
                let a = self.reg_operand();
                let b = self.reg_operand();
                let v = self.get_register_val(b);
                if !self.set_register_val(a, v, false) {
                    self.flow_error("Could not set local property at kTrackCmdSet");
                }
            }
            // kTrackCmdSeqGroupKill
            69 | 70 => {
                let a = self.reg_operand();
                let g = self.get_register_val(a);
                if g == 0 {
                    self.flow_error("kTrackCmdSeqGroupKill: No group ID");
                    return true;
                }
                let other = super::hm().and_then(|hm| hm.get_sequence_group_snd(g.cast_unsigned()));
                if let Some(o) = other
                    && thin(&o) != self.snd_addr()
                {
                    if o.is_playing() {
                        self.kill();
                    }
                    return true;
                }
                if let Some(hm) = super::hm() {
                    hm.set_sequence_group_snd(g.cast_unsigned(), Some(self.as_snd()));
                }
            }
            // throw: the error, then falls into case 90.
            87 => {
                self.flow_error("Track threw an exception (throw instruction)");
                self.op_set_patch_register();
            }
            90 => self.op_set_patch_register(),
            // kTrackCmdSetIndirect: reg[P1] = reg[reg[P2]]
            96 => {
                let a = self.fetch_i32();
                let b = self.fetch_i32();
                let v = self.get_register_val(self.get_register_val(b));
                if !self.set_register_val(a, v, false) {
                    self.flow_error("Could not set local property at kTrackCmdSetIndirect");
                }
            }
            // select the hit list: reg[a] == 0 → the definition's list,
            // else HitMan's list reg[a].
            67 => {
                let a = self.reg_operand();
                let id = self.get_register_val(a);
                if id == 0 {
                    let l = self.def_hit_list.borrow().clone();
                    *self.hit_list.borrow_mut() = l;
                } else {
                    let old = self.hit_list.borrow_mut().take();
                    drop(old);
                    let l = self.hm.as_ref().and_then(|hm| hm.get_hit_list(id.cast_unsigned()));
                    *self.hit_list.borrow_mut() = l;
                }
                if self.hit_list.borrow().is_none() {
                    self.flow_error("Undefined Hit List");
                }
            }
            // SetInstanceProperty(game object, reg[c], reg[a])
            88 => {
                let a = self.reg_operand();
                let value = self.get_register_val(a);
                self.reg_operand_unused();
                let obj = self.get_register_val(regs::GAME_OBJECT_ID);
                if obj == 0 {
                    self.flow_error("App data request has no game object id\n");
                    return true;
                }
                let c = self.reg_operand();
                let prop = self.get_register_val(c);
                match self.sys.as_ref().and_then(|s| s.get_snd_property_cache()) {
                    None => self.flow_error("Could not get global property cache"),
                    Some(pc) => {
                        // Returns the result of the generic (any-typed) overload.
                        if !pc.set_instance_property_u32(
                            obj.cast_unsigned(),
                            prop.cast_unsigned(),
                            value.cast_unsigned(),
                        ) {
                            self.flow_error("Could not set global property");
                        }
                    }
                }
            }
            // kTrackCmdSetGlobalLocal: reg[a] = global property P
            86 => {
                let a = self.reg_operand();
                let prop = self.fetch_i32();
                let mut v = 0u32;
                match self.sys.as_ref().and_then(|s| s.get_snd_property_cache()) {
                    None => self.flow_error("Could not get global property cache at kTrackCmdSetGlobalLocal"),
                    Some(pc) => match pc.get_global_property_u32(prop.cast_unsigned()) {
                        Some(x) => v = x,
                        None => self.flow_error("Could not get global property at kTrackCmdSetGlobalLocal"),
                    },
                }
                if !self.set_register_val(a, v.cast_signed(), false) {
                    self.flow_error("Could not set local property at kTrackCmdSetGlobalLocal");
                }
            }
            // playtrack reg[a]
            49 => {
                let a = self.reg_operand();
                let id = self.get_register_val(a);
                if id == 0 {
                    self.flow_error("Attempt to playtrack 0");
                    return true;
                }
                self.start_snd_dependent(id.cast_unsigned());
            }
            // kTrackCmdSetTargetLocal (a local set despite the name)
            75 => {
                let a = self.reg_operand();
                let b = self.reg_operand();
                let v = self.get_register_val(b);
                if !self.set_register_val(a, v, false) {
                    self.flow_error("Could not set local property at kTrackCmdSetTargetLocal");
                }
            }
            // reg[a] = hitlist[reg[b]] (index clamped to the last item)
            94 => {
                let a = self.reg_operand();
                let b = self.reg_operand();
                let hl = self.hit_list.borrow().clone();
                match hl {
                    None => self.flow_error("HitList is NULL"),
                    Some(l) => {
                        if l.num_items() != 0 {
                            let mut i = self.get_register_val(b);
                            if i >= l.num_items().cast_signed() {
                                i = l.num_items().cast_signed() - 1;
                            }
                            let v = l.get_value_by_index(i.cast_unsigned()).unwrap_or(0);
                            self.set_register_val(a, v, false);
                        } else {
                            self.flow_error("Attempt to index empty hitlist");
                        }
                    }
                }
            }
            // wait while reg[a] > reg[b] (re-run every 2 ms)
            81 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                if self.get_register_val(a) > self.get_register_val(b) {
                    self.pc_add(-3);
                    self.set_wait(2);
                }
            }
            // range compare
            84 => {
                let (a, b, c) = (self.reg_operand(), self.reg_operand(), self.reg_operand());
                let (va, vb, vc) = (self.get_register_val(a), self.get_register_val(b), self.get_register_val(c));
                self.st.borrow_mut().flag_less = va > vb;
                self.st.borrow_mut().flag_greater = va < vc;
                self.st.borrow_mut().flag_zero = va > vc || va < vb;
            }
            41 => self.op_binary(|x, y| x | y),
            // reads reg[a] (no effect)
            48 => {
                let a = self.reg_operand();
                let _ = self.get_register_val(a);
            }
            // mark
            32 => {
                let p = self.pc.borrow().clone();
                *self.mark.borrow_mut() = p;
            }
            // blt: less and not zero
            64 => {
                let off = self.fetch_i32();
                if self.st.borrow().flag_less && !self.st.borrow().flag_zero {
                    self.jump(off);
                }
            }
            // beq
            61 => {
                let off = self.fetch_i32();
                if self.st.borrow().flag_zero {
                    self.jump(off);
                }
            }
            // kTrackCmdSetDirect: reg[P1] = reg[P2]
            95 => {
                let a = self.fetch_i32();
                let b = self.fetch_i32();
                let v = self.get_register_val(b);
                if !self.set_register_val(a, v, false) {
                    self.flow_error("Could not set local property at kTrackCmdSetDirect");
                }
            }
            // test reg[a]
            13 => {
                let a = self.reg_operand();
                let v = self.get_register_val(a);
                self.st.borrow_mut().flag_zero = v == 0;
                self.st.borrow_mut().flag_greater = v > 0;
                self.st.borrow_mut().flag_less = v < 0;
            }
            47 => self.op_unary(|x| x.wrapping_sub(1)),
            36 => {
                if let Some(l) = self.hit_list.borrow().clone() {
                    l.remove_all();
                }
            }
            // stop tracks whose definition id is reg[a]
            89 => {
                let a = self.reg_operand();
                let id = self.get_register_val(a);
                if id == 0 {
                    return true;
                }
                if let Some(sys) = &self.sys {
                    sys.enumerate_targets(&mut |t| enum_func_track(t, id.cast_unsigned(), false));
                }
            }
            // stop if reg[a] == 0
            27 => {
                let a = self.reg_operand();
                if self.get_register_val(a) == 0 {
                    self.stop();
                }
            }
            26 => {
                self.stop();
            }
            35 => {
                let a = self.reg_operand();
                let v = self.get_register_val(a);
                if let Some(l) = self.hit_list.borrow().clone() {
                    l.remove(v);
                }
            }
            // HitMan->Callback(reg[a], reg[b]) (returns 0)
            33 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                let (va, vb) = (self.get_register_val(a), self.get_register_val(b));
                if let Some(hm) = super::hm() {
                    hm.callback(va, vb);
                }
            }
            // kTrackCmdLoadb
            3 => {
                let a = self.reg_operand();
                let v = self.fetch_u8();
                if !self.set_register_val(a, i32::from(v), false) {
                    self.flow_error("Could not set register at kTrackCmdLoadb");
                }
            }
            // note for reg[b] ticks
            0 => {
                let a = self.reg_operand();
                let _ = self.get_register_val(a);
                let b = self.reg_operand();
                {
                    let v = self.get_register_val(b);
                    self.st.borrow_mut().note_ticks = v;
                };
                if !self.note_on() {
                    let _ = self.get_register_val(regs::PATCH);
                    self.flow_error("Could not set patch - file or resource not found");
                }
            }
            // note on (operand byte skipped)
            1 => {
                self.pc_add(1);
                self.note_on();
            }
            // stop the patch (operand byte skipped)
            2 => {
                self.pc_add(1);
                if let Some(s) = self.patch_sound() {
                    return s.stop();
                }
            }
            // duck: priority = reg(-5333541)
            82 => {
                let pri = self.get_register_val(regs::DUCK_PRIORITY);
                if let Some(hm) = &self.hm_service() {
                    hm.duck_map_set_sndob_pri(&self.as_snd(), pri);
                }
            }
            // kTrackCmdLoadl
            4 => {
                let a = self.reg_operand();
                let v = self.fetch_i32();
                if !self.set_register_val(a, v, false) {
                    self.flow_error("Could not set register at kTrackCmdLoadl");
                }
            }
            // nor: reg[a] = reg[a] == 0 && reg[b] == 0
            42 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                let v = if self.get_register_val(a) == 0 { i32::from(self.get_register_val(b) == 0) } else { 0 };
                self.set_register_val(a, v, false);
            }
            15 => self.op_binary(i32::wrapping_add),
            // wait for the note to end (re-run every 2 ms)
            10 => {
                if self.patch_regs.borrow().is_none() {
                    return true;
                }
                let playing = self.patch_sound().is_some_and(|s| s.is_playing());
                if playing {
                    self.pc_add(-1);
                    self.set_wait(2);
                }
            }
            // reg[b] = GetID() of sequence group reg[a]'s sound
            72 => {
                let a = self.reg_operand();
                let b = self.reg_operand();
                let g = self.get_register_val(a);
                if g == 0 {
                    self.flow_error("Illegal sequence group ID");
                    return true;
                }
                let s = super::hm().and_then(|hm| hm.get_sequence_group_snd(g.cast_unsigned()));
                let v = s.map_or(0, |s| s.get_id().cast_signed());
                self.set_register_val(b, v, false);
            }
            // wait reg[a] ms
            8 => {
                let a = self.reg_operand();
                self.set_wait(self.get_register_val(a));
            }
            // call entry point E
            9 => {
                let id = self.fetch_i32();
                let ret = self.pc.borrow().clone();
                if let Some(r) = ret {
                    self.call_stack.borrow_mut().push_front(r);
                }
                let target = self.hm_service().and_then(|hm| hm.track_data_entry_point(id.cast_unsigned()));
                *self.pc.borrow_mut() = target;
            }
            // call J
            6 => {
                let off = self.fetch_i32();
                let ret = self.pc.borrow().clone();
                if let Some(r) = ret {
                    self.call_stack.borrow_mut().push_front(r);
                }
                self.jump(off);
            }
            // return; with an empty stack falls into case 11 (end)
            7 => {
                let r = self.call_stack.borrow_mut().pop_front();
                match r {
                    Some(r) => *self.pc.borrow_mut() = Some(r),
                    None => self.op_end(),
                }
            }
            11 => self.op_end(),
            // reg[a] = reg[reg[b]]
            30 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                let v = self.get_register_val(self.get_register_val(b));
                self.set_register_val(a, v, false);
            }
            37 => {
                let a = self.reg_operand();
                let v = self.get_register_val(a);
                if let Some(l) = self.hit_list.borrow().clone() {
                    l.set_criterion(v);
                }
            }
            16 => self.op_binary(i32::wrapping_sub),
            // wait while reg[a] <= reg[b]
            78 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                if self.get_register_val(a) <= self.get_register_val(b) {
                    self.pc_add(-3);
                    self.set_wait(2);
                }
            }
            // jump J
            12 => {
                let off = self.fetch_i32();
                self.jump(off);
            }
            20 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                let v = i32::from(self.get_register_val(a) < self.get_register_val(b));
                self.set_register_val(a, v, false);
            }
            // not
            22 => {
                let a = self.reg_operand();
                let v = i32::from(self.get_register_val(a) == 0);
                self.set_register_val(a, v, false);
            }
            18 => self.op_binary(i32::wrapping_mul),
            // reg[a] = HitMan->Random(reg[c], reg[b]): in [reg[b], reg[c])
            23 => {
                let (a, b, c) = (self.reg_operand(), self.reg_operand(), self.reg_operand());
                let (vb, vc) = (self.get_register_val(b), self.get_register_val(c));
                let v = super::hm().map_or(0, |hm| hm.random(vc, vb));
                self.set_register_val(a, v, false);
            }
            // reg[a] = hitlist.Choose()
            38 => {
                let a = self.reg_operand();
                let hl = self.hit_list.borrow().clone();
                match hl {
                    None => self.flow_error("HitList is NULL"),
                    Some(l) => {
                        if l.num_items() != 0 {
                            let v = l.choose();
                            self.set_register_val(a, v, false);
                        } else {
                            self.flow_error("Attempt to choose from empty hitlist");
                        }
                    }
                }
            }
            43 => self.op_binary(|x, y| x ^ y),
            // signed division (divergence: /0 → 0, MIN/-1 wraps)
            17 => self.op_binary(|x, y| if y == 0 { 0 } else { x.wrapping_div(y) }),
            46 => self.op_unary(|x| x.wrapping_add(1)),
            // unduck
            83 => {
                if let Some(hm) = &self.hm_service() {
                    hm.duck_map_set_sndob_pri(&self.as_snd(), 0);
                }
            }
            // bne
            62 => {
                let off = self.fetch_i32();
                if !self.st.borrow().flag_zero {
                    self.jump(off);
                }
            }
            // play the patch with the four play arguments
            91 => {
                let a1 = self.get_register_val(regs::PLAY_ARG1);
                let a2 = self.get_register_val(regs::PLAY_ARG2);
                let a3 = self.get_register_val(regs::PLAY_ARG3);
                let a4 = self.get_register_val(regs::PLAY_ARG4);
                if let Some(s) = self.patch_sound() {
                    s.play_args(a1, a2, a3, a4);
                }
            }
            // reg[a] = min(reg[a], L)
            44 => {
                let a = self.reg_operand();
                let l = self.fetch_i32();
                if self.get_register_val(a) > l {
                    self.set_register_val(a, l, false);
                }
            }
            34 => {
                let a = self.reg_operand();
                let v = self.get_register_val(a);
                if let Some(l) = self.hit_list.borrow().clone() {
                    l.add(v);
                }
            }
            // abs (INT_MIN stays INT_MIN)
            24 => self.op_unary(|x| if x > 0 { x } else { x.wrapping_neg() }),
            // compare
            19 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                let (va, vb) = (self.get_register_val(a), self.get_register_val(b));
                self.st.borrow_mut().flag_zero = va == vb;
                self.st.borrow_mut().flag_greater = va > vb;
                self.st.borrow_mut().flag_less = va < vb;
            }
            // loop to mark
            31 => {
                let m = self.mark.borrow().clone();
                *self.pc.borrow_mut() = m;
            }
            // bgt: greater and not zero
            63 => {
                let off = self.fetch_i32();
                if self.st.borrow().flag_greater && !self.st.borrow().flag_zero {
                    self.jump(off);
                }
            }
            // ble: less or zero
            66 => {
                let off = self.fetch_i32();
                if self.st.borrow().flag_less || self.st.borrow().flag_zero {
                    self.jump(off);
                }
            }
            // reg[a] = app data field reg[c] of the game object
            71 => {
                let a = self.reg_operand();
                self.reg_operand_unused();
                let c = self.reg_operand();
                let obj = self.get_register_val(regs::GAME_OBJECT_ID);
                if obj == 0 {
                    self.flow_error("App data request has no game object id\n");
                    return true;
                }
                let field = self.get_register_val(c);
                match super::hm().and_then(|hm| hm.get_source_data_field(obj, field)) {
                    Some(v) => {
                        self.set_register_val(a, v, false);
                    }
                    None => self.flow_error("Illegal source parameter request"),
                }
            }
            // nand: reg[a] = reg[a] == 0 || reg[b] == 0
            40 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                let v = if self.get_register_val(a) == 0 { 1 } else { i32::from(self.get_register_val(b) == 0) };
                self.set_register_val(a, v, false);
            }
            // wait while reg[a] < reg[b]
            80 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                if self.get_register_val(a) < self.get_register_val(b) {
                    self.pc_add(-3);
                    self.set_wait(2);
                }
            }
            // bge: greater or zero
            65 => {
                let off = self.fetch_i32();
                if self.st.borrow().flag_greater || self.st.borrow().flag_zero {
                    self.jump(off);
                }
            }
            // kTrackCmdSetLocalTarget: target.reg[a] = reg[b]
            74 => {
                let a = self.reg_operand();
                let b = self.reg_operand();
                let v = self.get_register_val(b);
                let t = self.target.borrow().clone();
                let Some(t) = t else { return true };
                if !t.set_register_val(a, v, false) {
                    self.flow_error("Could not set register at kTrackCmdSetLocalTarget");
                }
            }
            // kill tracks whose definition id is reg[a]; 0 kills itself
            50 => {
                let a = self.reg_operand();
                let id = self.get_register_val(a);
                if id == 0 {
                    self.kill();
                    return true;
                }
                if let Some(sys) = &self.sys {
                    sys.enumerate_targets(&mut |t| enum_func_track(t, id.cast_unsigned(), true));
                }
            }
            // wait while reg[a] != reg[b]
            76 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                if self.get_register_val(a) != self.get_register_val(b) {
                    self.pc_add(-3);
                    self.set_wait(2);
                }
            }
            // sequence group with fade-out of the playing member
            68 => {
                let a = self.reg_operand();
                let g = self.get_register_val(a);
                let other = super::hm().and_then(|hm| hm.get_sequence_group_snd(g.cast_unsigned()));
                if let Some(o) = other
                    && thin(&o) != self.snd_addr()
                    && o.is_playing()
                    && let Some(t) = o.clone().query_track_player()
                {
                    let r = t.as_register_set();
                    if r.get_register_val(regs::FADE_VOLUME) == 0 {
                        o.kill();
                        return true;
                    }
                    if r.get_register_val(regs::FADE_ACTIVE) == 0
                        || r.get_register_val(regs::FADE_REGISTER) != regs::FADE_VOLUME
                    {
                        r.set_register_val(regs::FADE_RATE, 50000, false);
                        r.set_register_val(regs::FADE_REGISTER, regs::FADE_VOLUME, false);
                        r.set_register_val(regs::FADE_ACTIVE, 1, false);
                    }
                    *self.pc.borrow_mut() = op_pos;
                    self.set_wait(2);
                    return true;
                }
                if let Some(hm) = super::hm() {
                    hm.set_sequence_group_snd(g.cast_unsigned(), Some(self.as_snd()));
                }
            }
            // reg[a] = max(reg[a], L)
            45 => {
                let a = self.reg_operand();
                let l = self.fetch_i32();
                if self.get_register_val(a) < l {
                    self.set_register_val(a, l, false);
                }
            }
            // wait while reg[a] == reg[b]
            77 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                if self.get_register_val(a) == self.get_register_val(b) {
                    self.pc_add(-3);
                    self.set_wait(2);
                }
            }
            // wait while reg[a] >= reg[b]
            79 => {
                let (a, b) = (self.reg_operand(), self.reg_operand());
                if self.get_register_val(a) >= self.get_register_val(b) {
                    self.pc_add(-3);
                    self.set_wait(2);
                }
            }
            // kTrackCmdSetLocalGlobal: global property reg[a] = reg[b]
            85 => {
                let a = self.reg_operand();
                let prop = self.get_register_val(a);
                let b = self.reg_operand();
                let v = self.get_register_val(b);
                match self.sys.as_ref().and_then(|s| s.get_snd_property_cache()) {
                    None => self.flow_error("Could not get global property cache at kTrackCmdSetLocalGlobal"),
                    Some(pc) => {
                        // Returns the result of the generic (any-typed) overload.
                        if !pc.set_global_property_u32(prop.cast_unsigned(), v.cast_unsigned()) {
                            self.flow_error("Could not set global property at kTrackCmdSetLocalGlobal");
                        }
                    }
                }
            }
            14 | 28 | 29 | 92 | 93 => {}
            // 25, 51..=60 and bytes 0, 98..=255
            _ => self.flow_error("Illegal Instruction"),
        }
        true
    }

    /// `HM()` or the constructor's `HitMan`.
    fn hm_service(&self) -> Option<Rc<HitMan>> {
        super::hm().or_else(|| self.hm.clone())
    }

    fn op_binary(&self, f: impl Fn(i32, i32) -> i32) {
        let (a, b) = (self.reg_operand(), self.reg_operand());
        let v = f(self.get_register_val(a), self.get_register_val(b));
        self.set_register_val(a, v, false);
    }

    fn op_unary(&self, f: impl Fn(i32) -> i32) {
        let a = self.reg_operand();
        let v = f(self.get_register_val(a));
        self.set_register_val(a, v, false);
    }

    /// Case 11 (and 7 with an empty call stack): end of the track.
    fn op_end(&self) {
        if !self.st.borrow().running {
            return;
        }
        self.st.borrow_mut().running = false;
        self.release();
    }

    /// Case 90: patch.reg[a] = reg[b] (no NULL check on the patch in the
    /// original).
    fn op_set_patch_register(&self) {
        let a = self.reg_operand();
        let b = self.reg_operand();
        let v = self.get_register_val(b);
        if let Some(p) = self.patch_regs.borrow().clone() {
            p.set_register_val(a, v, false);
        }
    }

    // -- timer --------------------------------------------------------------

    pub fn handle_timer_callback(&self, dt: i32) {
        if self.st.borrow().paused {
            return;
        }
        let srcs = self.sources.borrow().clone();
        let mut keep = Vec::new();
        for s in srcs {
            if s.is_playing() {
                keep.push(s);
            }
        }
        *self.sources.borrow_mut() = keep;
        if !self.st.borrow().running && self.sources.borrow().is_empty() {
            self.kill();
            return;
        }
        if self.get_register_val(regs::FADE_ACTIVE) != 0 {
            let reg = self.get_register_val(regs::FADE_REGISTER);
            let cur = self.get_register_val(reg);
            let target = self.get_register_val(regs::FADE_TARGET);
            let rate = self.get_register_val(regs::FADE_RATE);
            if rate == 0 {
                self.set_register_val(regs::FADE_ACTIVE, 0, false);
            }
            let step = if (cur < target) == (rate > 0) { rate } else { rate.wrapping_neg() };
            let mut nv = (step.wrapping_mul(dt) / 1000).wrapping_add(cur);
            if (step > 0 && nv > target) || (step < 0 && nv < target) {
                self.set_register_val(regs::FADE_ACTIVE, 0, false);
                nv = target;
            }
            self.set_register_val(reg, nv, false);
        }
        if self.st.borrow().kill_when_fade_done && self.get_register_val(regs::FADE_ACTIVE) == 0 {
            self.st.borrow_mut().kill_when_fade_done = false;
            self.kill();
            return;
        }
        let w = self.st.borrow().wait;
        if w != 0 {
            self.st.borrow_mut().wait = w - if w < dt { w } else { dt };
        }
        let mut count = 0u32;
        while !self.st.borrow().paused && self.st.borrow().running && self.st.borrow().wait == 0 {
            self.do_command();
            if count >= MAX_INSTRUCTIONS_WITHOUT_WAIT {
                // Every instruction past the limit reports; the handler decides what happens to the
                // track (the default one kills it, which ends this loop).
                if let Some(hm) = self.hm_service() {
                    hm.handle_track_flow_error(
                        &self.me(),
                        "Too many instructions executed without wait (infinite loop?)",
                    );
                }
                if count >= INSTRUCTION_HARD_CAP && self.st.borrow().running {
                    self.op_end();
                    break;
                }
            }
            count += 1;
        }
        let n = self.st.borrow().note_ticks;
        if n == 0 {
            return;
        }
        // Decrements, wrapping on underflow.
        let n = n.wrapping_sub(1);
        self.st.borrow_mut().note_ticks = n;
        if n != 0 || self.patch_regs.borrow().is_none() {
            return;
        }
        if let Some(s) = self.patch_sound() {
            s.stop();
        }
    }

    // -- playback ------------------------------------------------------------

    pub fn play_pause(&self) -> bool {
        let cg = self.get_register_val(regs::CONTROL_GROUP);
        if cg != 0
            && let Some(g) = super::hm().map(|hm| hm.control_group(cg))
            && let Some(s) = g.as_igzsnd()
            && s.get_volume() == 0
        {
            return true;
        }
        if self.is_playing() && self.is_paused() {
            self.st.borrow_mut().paused = true;
            return SndInterface::unpause(self);
        }
        self.st.borrow_mut().kill_when_fade_done = false;
        if self.get_register_val(regs::FADE_IN_TIME) != 0 {
            if self.get_register_val(regs::FADE_ACTIVE) != 0 {
                let t = self.get_register_val(regs::FADE_TARGET);
                self.set_register_val(regs::FADE_VOLUME, t, true);
            }
            self.set_register_val(regs::FADE_REGISTER, regs::FADE_VOLUME, true);
            let v = self.get_register_val(regs::FADE_VOLUME);
            self.set_register_val(regs::FADE_TARGET, v, true);
            self.set_register_val(regs::FADE_VOLUME, 0, true);
            let t = self.get_register_val(regs::FADE_TARGET).wrapping_mul(1000);
            let d = self.get_register_val(regs::FADE_IN_TIME);
            let rate = if d == 0 { 0 } else { t.wrapping_div(d) };
            self.set_register_val(regs::FADE_RATE, rate, true);
            if self.get_register_val(regs::FADE_RATE) != 0 {
                self.set_register_val(regs::FADE_ACTIVE, 1, false);
            }
        }
        self.st.borrow_mut().paused = false;
        let p = self.get_register_val(regs::PATCH);
        self.set_register_val(regs::PATCH, p, false);
        self.update_vol_pan();
        let ep = self.get_register_val(regs::ENTRY_POINT);
        if !self.set_register_val(regs::ENTRY_POINT, ep, false) {
            return false;
        }
        let s = self.start.borrow().clone();
        *self.pc.borrow_mut() = s.clone();
        *self.mark.borrow_mut() = s;
        let l = self.def_hit_list.borrow().clone();
        *self.hit_list.borrow_mut() = l;
        let hl = self.get_register_val(regs::HIT_LIST);
        if hl != 0 {
            match super::hm().and_then(|hm| hm.get_hit_list(hl.cast_unsigned())) {
                Some(l) => *self.hit_list.borrow_mut() = Some(l),
                None => return false,
            }
        }
        {
            let v = self.get_register_val(regs::START_DELAY);
            self.st.borrow_mut().wait = v;
        };
        self.update_pitch();
        // The track holds one reference on itself while it runs, taken only when it starts running.
        let was_running = std::mem::replace(&mut self.st.borrow_mut().running, true);
        if !was_running {
            self.add_ref();
        }
        self.set_register_val(regs::PLAYING, 1, false);
        true
    }

    /// Plays sound `id` as a source of this track, copying the local registers it does not have.
    pub fn start_snd_dependent(&self, id: u32) -> bool {
        let Some(mgr) = self.mgr.clone().or_else(com::snd_mgr) else { return false };
        let Some(snd) = mgr.get_snd(id, 0, None) else {
            return false;
        };
        self.sources.borrow_mut().push(snd.clone());
        let local = self.local_set();
        if let (Some(regs_), Some(local)) = (snd.clone().query_register_set(), local) {
            for (k, img) in local.entries() {
                if !regs_.has_register_val(k.cast_signed()) {
                    let mut b = [0u8; 4];
                    let n = img.len().min(4);
                    b[..n].copy_from_slice(&img[..n]);
                    regs_.set_register_val(k.cast_signed(), i32::from_le_bytes(b), true);
                }
            }
        }
        let a1 = self.get_register_val(regs::PLAY_ARG1);
        let a2 = self.get_register_val(regs::PLAY_ARG2);
        let a3 = self.get_register_val(regs::PLAY_ARG3);
        let a4 = self.get_register_val(regs::PLAY_ARG4);
        snd.play_args(a1, a2, a3, a4);
        true
    }

    pub fn note_on(&self) -> bool {
        if self.patch_regs.borrow().is_none() {
            self.flow_error("Attempt to play note with no channel");
            return false;
        }
        self.update_patch();
        let r = match self.patch_sound() {
            Some(s) => s.play(1024, false, 1),
            None => false,
        };
        self.update_vol_pan();
        self.update_pitch();
        r
    }

    /// `CancelNote`: kills the patch when it plays.
    pub fn cancel_note(&self) -> bool {
        if self.patch_regs.borrow().is_none() {
            return true;
        }
        if let Some(s) = self.patch_sound()
            && s.is_playing()
        {
            s.kill();
        }
        true
    }

    /// Step: `PlayPause` when idle, Pause(false), one instruction.
    pub fn step(&self) -> bool {
        if !self.is_playing() {
            self.play_pause();
        }
        SndInterface::pause(self, false);
        self.do_command()
    }

    pub fn update_patch(&self) -> bool {
        let patch = self.get_register_val(regs::PATCH);
        let own = self.get_register_val(regs::SELF_ID);
        if own != 0 && patch == own {
            self.flow_error("Recursive sound id");
            return false;
        }
        if patch != self.st.borrow().patch_id {
            let a = self.patch_regs.borrow_mut().take();
            drop(a);
            let b = self.patch_snd.borrow_mut().take();
            drop(b);
            self.st.borrow_mut().patch_id = patch;
        }
        if patch != 0 && self.patch_regs.borrow().is_none() {
            let r = self
                .mgr
                .clone()
                .or_else(com::snd_mgr)
                .and_then(|m| m.get_snd(patch.cast_unsigned(), 0, None))
                .and_then(super::super::interfaces::SndInterface::query_register_set);
            if let Some(r) = r {
                *self.patch_regs.borrow_mut() = Some(r);
            } else {
                self.flow_error("Sample file not found");
                return false;
            }
        }
        let pr = self.patch_regs.borrow().clone();
        if let Some(pr) = pr {
            let old = self.patch_snd.borrow_mut().take();
            drop(old);
            let s = pr.clone().query_snd();
            *self.patch_snd.borrow_mut() = s;
            let semid = self.get_register_val(regs::SEM);
            if semid != 0 {
                let sem = self.hm.as_ref().and_then(|hm| hm.get_sem(semid.cast_unsigned()));
                *self.sem.borrow_mut() = sem.clone();
                if let Some(sem) = sem {
                    sem.configure_channel(&self.as_register_set(), &pr);
                }
            }
            let lp = self.get_register_val(regs::LOOP);
            pr.set_register_val(regs::LOOP, lp, false);
            self.update_vol_pan();
        }
        self.update_pitch();
        true
    }

    /// `UpdateVolPan`: the sem's UpdateVolPan(this, patch).
    pub fn update_vol_pan(&self) -> bool {
        let pr = self.patch_regs.borrow().clone();
        let sem = self.sem.borrow().clone();
        match (pr, sem) {
            (Some(pr), Some(sem)) => {
                sem.update_vol_pan(&self.as_register_set(), &pr);
                true
            }
            _ => false,
        }
    }

    /// Sets the patch frequency: on first use, the patch's base frequency. The result is randomized between pitch offsets `PITCH_LOW` and `PITCH_HIGH` semitones (`f·2^(hi/12)` to `f·2^(lo/12)`, truncated) and written to the patch.
    pub fn update_pitch(&self) -> bool {
        let Some(pr) = self.patch_regs.borrow().clone() else { return false };
        let Some(snd) = pr.clone().query_snd() else { return false };
        if !snd.is_loaded() {
            return false;
        }
        if !self.has_register_val(regs::FREQUENCY) {
            let f = snd.get_original_frequency();
            self.set_register_val(regs::FREQUENCY, f, false);
        }
        let lo = self.get_register_val(regs::PITCH_LOW);
        let hi = self.get_register_val(regs::PITCH_HIGH);
        let mut f = self.get_register_val(regs::FREQUENCY);
        if (lo | hi) != 0 {
            const SEMITONE: f64 = 1.0594630943592953;
            let fd = f64::from(f);
            // Uses the x86 libm `pow` double implementation.
            let low = if lo != 0 { framework::x86_libm::pow(SEMITONE, f64::from(lo)) * fd } else { fd };
            let high = if hi != 0 { fd * framework::x86_libm::pow(SEMITONE, f64::from(hi)) } else { fd };
            f = super::hm().map_or(0, |hm| hm.random(cvtt_f64_i32(high), cvtt_f64_i32(low)));
            self.set_register_val(regs::FREQUENCY, f, true);
        }
        pr.set_register_val(regs::FREQUENCY, f, false);
        if self.has_register_val(regs::PITCH_MULTIPLIER) {
            self.handle_notify_set_property_value(regs::PITCH_MULTIPLIER);
        }
        if self.has_register_val(regs::TIME_MULTIPLIER) {
            self.handle_notify_set_property_value(regs::TIME_MULTIPLIER);
        }
        true
    }

    /// `SetTrackDataEntryPoint`: pc = start = mark = block + offset.
    pub fn set_track_data_entry_point(&self, id: u32) -> bool {
        let Some(hm) = self.hm_service() else { return false };
        match hm.get_track_data_block_and_offset(id) {
            Some((block, off)) => {
                let data = block.data_start_address();
                *self.base.borrow_mut() = Some(data.clone());
                let p = CodePtr::new(data, off as usize);
                *self.pc.borrow_mut() = Some(p.clone());
                *self.start.borrow_mut() = Some(p.clone());
                *self.mark.borrow_mut() = Some(p);
                true
            }
            None => false,
        }
    }

    // -- definition ----------------------------------------------------------

    #[allow(
        clippy::needless_pass_by_value,
        reason = "takes the definition over, as SetTrackDef does; it is released when the call returns"
    )]
    pub fn set_track_def(&self, def: Rc<PropertySet>) -> bool {
        let local = self.local_set();
        match local {
            None => self.sets.borrow_mut()[0] = Some(Rc::new(PropertySet::new())),
            Some(l) => l.clear_all(),
        }
        self.sets.borrow_mut()[1] = Some(def.clone());
        let mut cur = def.clone();
        let mut slot = 2usize;
        while let Some(parent) = any::value_u32(&cur, regs::PARENT.cast_unsigned()) {
            if parent == 0 {
                break;
            }
            let key = resources::key(ids::TYPE_TRACKDEF, ids::GROUP_HITMAN_DEFAULTS, parent);
            let next = match &self.mgr {
                Some(m) => m.get_resource(&key),
                None => resources::get_resource(&key),
            }
            .and_then(|r| r.property_set());
            let Some(next) = next else { break };
            if slot < NUM_SET_SLOTS {
                self.sets.borrow_mut()[slot] = Some(next.clone());
            }
            slot += 1;
            cur = next;
            if slot > 64 {
                // A cyclic chain loops forever in the original.
                break;
            }
        }
        let ep = self.get_register_val(regs::ENTRY_POINT);
        if ep != 0 {
            self.set_track_data_entry_point(ep.cast_unsigned());
        }
        let semid = self.get_register_val(regs::SEM);
        if semid != 0 {
            let sem = self.hm.as_ref().and_then(|hm| hm.get_sem(semid.cast_unsigned()));
            *self.sem.borrow_mut() = sem;
        }
        if let Some(r) = res::persist_resource_of_set(&def) {
            SndInterface::set_id(self, r.get_instance());
        }
        true
    }

    /// `GetTrackDef`: the track definition.
    pub fn get_track_def(&self) -> Option<Rc<PropertySet>> {
        self.sets.borrow()[1].clone()
    }

    /// `SetHitList`: the definition's hit list (f150).
    pub fn set_hit_list(&self, l: Option<Rc<HitList>>) -> bool {
        *self.def_hit_list.borrow_mut() = l;
        true
    }

    /// `GetHitList`: the current hit list (f158).
    pub fn get_hit_list(&self) -> Option<Rc<HitList>> {
        self.hit_list.borrow().clone()
    }

    /// Reset: clears the local registers.
    pub fn reset(&self) -> bool {
        if let Some(l) = self.local_set() {
            l.clear_all();
        }
        true
    }

    /// `CompletionTime`: data size / average bytes per second of the patch's
    /// data source (seconds), 0 without one.
    pub fn completion_time(&self) -> f32 {
        let Some(pr) = self.patch_regs.borrow().clone() else { return 0.0 };
        let Some(h) = pr.clone().query_data_source_holder() else {
            return 0.0;
        };
        let Some(ds) = h.get_data_source() else { return 0.0 };
        let wf = ds.get_wave_format();
        if wf.avg_bytes_per_sec != 0 {
            ds.get_data_size().to_f32_lossy() / wf.avg_bytes_per_sec.to_f32_lossy()
        } else {
            0.0
        }
    }

    /// `UpdateArgs`: 0.
    pub fn update_args(&self, _a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        false
    }
    pub fn set_error_condition(&self) {
        self.st.borrow_mut().error_condition = true;
    }
    pub fn get_error_condition(&self) -> bool {
        self.st.borrow().error_condition
    }
    /// `CurrentPlayPosition`: pc while playing, else start.
    pub fn current_play_position(&self) -> Option<CodePtr> {
        if self.is_playing() { self.pc.borrow().clone() } else { self.start.borrow().clone() }
    }
    /// `GetSourceFilenameAndLineNum`: `IsPlaying()`, returns 0.
    pub fn get_source_filename_and_line_num(&self) -> Option<(String, i32)> {
        let _ = self.is_playing();
        None
    }
    /// `GetLocalRegisterVal` → `GetRegisterVal`.
    pub fn get_local_register_val(&self, id: i32) -> i32 {
        self.get_register_val(id)
    }
    /// `UpdateView` → `UpdateVolPan`.
    pub fn update_view(&self) -> bool {
        self.update_vol_pan()
    }

    // -- sources (SndMultipleSources) ---------------------------------

    pub fn source_list(&self) -> Vec<u32> {
        self.st.borrow().source_ids.iter().copied().collect()
    }
    /// The insertion is guarded by an inverted lookup: `lower_bound(id)` must find `id` already in the set (an empty set or a missing id goes straight to `UpdateSources`), and then the find-equal step finds it and inserts nothing. So the source set stays empty forever: `add_source` is `UpdateSources`, `SourceList` is empty and `RemoveSource` returns false.
    pub fn add_source(&self, _id: u32) -> bool {
        self.update_sources()
    }
    pub fn remove_source(&self, id: u32) -> bool {
        if !self.st.borrow_mut().source_ids.remove(&id) {
            return false;
        }
        self.update_sources()
    }
    pub fn remove_all_sources(&self) -> bool {
        self.st.borrow_mut().source_ids.clear();
        self.update_sources()
    }
    pub fn update_sources(&self) -> bool {
        self.update_vol_pan();
        true
    }

    // -- notification ---------------------------------------------------------

    /// Switches on the notified property id.
    pub fn handle_notify_set_property_value(&self, id: i32) -> bool {
        let v = self.get_register_val(id);
        match id {
            regs::TARGET => {
                let old = self.target.borrow_mut().take();
                drop(old);
                if v == 0 {
                    return true;
                }
                let srcs = self.sources.borrow().clone();
                for s in srcs {
                    if s.get_id() == v.cast_unsigned() {
                        // QI for PropertySetT (0xEBB10CDD): no track or
                        // channel answers it, so the target is never set.
                        // A property set answers but is not a register set, so the target stays unset.
                        if framework::object::role::<PropertySet, _>(&s).is_none() {
                            self.flow_error("Attempt to set target to object with no register interface");
                        }
                        return true;
                    }
                }
                true
            }
            regs::PATCH => {
                self.update_patch();
                true
            }
            regs::ENTRY_POINT => self.set_track_data_entry_point(v.cast_unsigned()),
            regs::ROLLOFF_FACTOR
            | regs::PITCH_MULTIPLIER
            | regs::INPUT_DRY_LEVEL
            | regs::TIME_MULTIPLIER
            | regs::INPUT_EFFECT_LEVEL => {
                if let Some(p) = self.patch_regs.borrow().clone() {
                    let f = self.get_register_float(id.cast_unsigned());
                    p.set_register_float(id.cast_unsigned(), f, false);
                }
                true
            }
            regs::FADE_TARGET => {
                if v != 0 {
                    self.st.borrow_mut().kill_when_fade_done = false;
                }
                true
            }
            regs::PRIORITY
            | regs::FADE_OUT_TIME
            | -8496862
            | regs::HIGH_PASS_CUTOFF
            | -5655259
            | regs::LOW_PASS_CUTOFF
            | -791054
            | regs::LOOP
            | regs::FADE_IN_TIME => {
                if let Some(p) = self.patch_regs.borrow().clone() {
                    p.set_register_val(id, v, false);
                }
                true
            }
            regs::PAN
            | -12517482
            | regs::VEL_X
            | regs::POS_Z
            | regs::POS_Y
            | -11770272
            | regs::FADE_VOLUME
            | regs::VOLUME
            | regs::MAX_DISTANCE
            | regs::MIN_DISTANCE
            | regs::VEL_Y
            | -3755155
            | regs::DEFAULT_MIN_DISTANCE
            | regs::POS_X
            | regs::VEL_Z => {
                self.update_vol_pan();
                true
            }
            regs::PAUSE => {
                if self.patch_regs.borrow().is_some() {
                    let s = self.patch_sound();
                    if let Some(s) = s {
                        if self.get_register_val(regs::PAUSE) != 0 {
                            s.pause(false);
                        } else {
                            s.unpause();
                        }
                    }
                }
                true
            }
            regs::FREQUENCY => {
                self.update_pitch();
                true
            }
            _ => true,
        }
    }
}

use framework::cast::*;
use framework::x86::cvttsd2si as cvtt_f64_i32;

/// Kill / stop helper for the enumeration: the first update target that is a track whose definition's resource instance is `id` is killed (or stopped) and the walk ends.
fn enum_func_track(t: &Rc<dyn SndUpdateTarget>, id: u32, kill: bool) -> bool {
    let Some(track) = t.clone().query_track_player() else {
        return true;
    };
    let inst = track.get_track_def().and_then(|def| res::persist_resource_of_set(&def)).map(|r| r.get_instance());
    if inst == Some(id) {
        let s = HitTrackPlayer::as_snd(&track);
        if kill {
            s.kill();
        } else {
            s.stop();
        }
        return false;
    }
    true
}

impl Drop for HitTrackPlayer {
    fn drop(&mut self) {
        NUM_SOUND_OBJECTS.with(|n| n.set(n.get() - 1));
    }
}

crate::concrete_face!(HitTrackPlayer = ids::IID_IHITTRACKPLAYER);

/// Forwards the view update to the volume/pan update.
impl super::SndViewUpdateTarget for HitTrackPlayer {
    fn update_view(&self) {
        HitTrackPlayer::update_view(self);
    }
}

impl Object for HitTrackPlayer {
    // The track player's interfaces, in the order the game checks them, then
    // the resource part.
    // cIHitTrackPlayer and SndMultipleSources have no ported trait: the
    // track's concrete face.
    framework::interfaces! { HitTrackPlayer {
        dyn SndInterface,
        dyn Snd3D,
        dyn SndUpdateTarget,
        dyn super::SndViewUpdateTarget,
        id ids::IID_IHITTRACKPLAYER => |s| s.clone() as framework::DynObj,
        dyn SndRegisterSet,
        dyn Object,
        id super::IID_IGZSNDMULTIPLESOURCES => |s| s.clone() as framework::DynObj,
        dyn SndCompletionNotification,
        id super::IID_IGZPERSISTRESOURCE => |s| s.resource_key.is_some().then(|| res::persist_resource_face(s.clone())),
        id super::IID_IGZPERSISTRESOURCE_2 => |s| s.resource_key.is_some().then(|| res::persist_resource_face(s.clone())),
    } }
}

impl PersistResource for HitTrackPlayer {
    fn get_key(&self) -> ResourceKey {
        self.resource_key.as_ref().map_or(ResourceKey { type_id: 0, group_id: 0, instance_id: 0 }, std::cell::Cell::get)
    }
    fn set_key(&self, key: ResourceKey) -> bool {
        if let Some(k) = &self.resource_key {
            k.set(key);
        }
        true
    }
    /// cHitResource<cHitTrackPlayer>`::Read` returns 0.
    fn read(&self, _data: &[u8]) -> bool {
        false
    }
    fn write(&self) -> Option<Vec<u8>> {
        None
    }
}

impl SndRegisterSet for HitTrackPlayer {
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    /// Updates the condition flags, the local set, and every dependent track that does not define the id, then sends the notification (its result is returned unless `no_notify`).
    fn set_register_val(&self, id: i32, value: i32, no_notify: bool) -> bool {
        let id = map_legacy(id);
        self.st.borrow_mut().flag_zero = value == 0;
        self.st.borrow_mut().flag_greater = value > 0;
        self.st.borrow_mut().flag_less = value < 0;
        if let Some(l) = self.local_set() {
            any::set_u32(&l, id.cast_unsigned(), value.cast_unsigned());
        }
        let srcs = self.sources.borrow().clone();
        for s in srcs {
            let Some(t) = s.clone().query_track_player() else {
                continue;
            };
            if let Some(def) = t.get_track_def()
                && !def.has_value(id.cast_unsigned())
            {
                t.as_register_set().set_register_val(id, value, no_notify);
            }
        }
        if !no_notify {
            return self.handle_notify_set_property_value(id);
        }
        true
    }

    /// Returns the value of the first slot holding an `AnyUint32` value.
    fn get_register_val(&self, id: i32) -> i32 {
        let id = map_legacy(id).cast_unsigned();
        for s in self.slots().iter().flatten() {
            if let Some(v) = any::value_u32(s, id) {
                return v.cast_signed();
            }
        }
        0
    }

    /// `ClearRegisterVal`: clears it in every dependent track, notifies; the
    /// local set itself is not cleared.
    fn clear_register_val(&self, id: i32, no_notify: bool) {
        let id = map_legacy(id);
        let srcs = self.sources.borrow().clone();
        for s in srcs {
            if let Some(t) = s.clone().query_track_player() {
                t.as_register_set().clear_register_val(id, false);
            }
        }
        if !no_notify {
            self.handle_notify_set_property_value(id);
        }
    }

    /// Checks only the local set and the track definition.
    fn has_register_val(&self, id: i32) -> bool {
        let id = map_legacy(id).cast_unsigned();
        let slots = self.slots();
        if slots[0].as_ref().is_some_and(|s| s.has_value(id)) {
            return true;
        }
        slots[1].as_ref().is_some_and(|s| s.has_value(id))
    }

    /// No legacy mapping. Dependent tracks get the truncated value through `set_register_val`.
    fn set_register_float(&self, id: u32, value: f32, no_notify: bool) -> bool {
        self.st.borrow_mut().flag_greater = value > 0.0;
        self.st.borrow_mut().flag_zero = value == 0.0;
        self.st.borrow_mut().flag_less = value < 0.0;
        if let Some(l) = self.local_set() {
            any::set_f32(&l, id, value);
        }
        let srcs = self.sources.borrow().clone();
        if !srcs.is_empty() {
            let iv = cvtt_f32_i32(value);
            for s in srcs {
                let Some(t) = s.clone().query_track_player() else {
                    continue;
                };
                if let Some(def) = t.get_track_def()
                    && !def.has_value(id)
                {
                    t.as_register_set().set_register_val(id.cast_signed(), iv, no_notify);
                }
            }
        }
        if !no_notify {
            return self.handle_notify_set_property_value(id.cast_signed());
        }
        true
    }

    /// No legacy mapping. Reads the first slot holding an `AnyFloat32` value.
    fn get_register_float(&self, id: u32) -> f32 {
        for s in self.slots().iter().flatten() {
            if let Some(v) = any::value_f32(s, id) {
                return v;
            }
        }
        0.0
    }
}

impl SndUpdateTarget for HitTrackPlayer {
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn query_track_player(self: Rc<Self>) -> Option<Rc<crate::hitman::HitTrackPlayer>> {
        Some(self)
    }
    fn query_view_update_target(self: Rc<Self>) -> Option<Rc<dyn crate::hitman::SndViewUpdateTarget>> {
        Some(self)
    }
    /// Update(dt) → HandleTimerCallback(dt).
    fn update(&self, dt: i32) -> bool {
        self.handle_timer_callback(dt);
        false
    }
}

impl SndCompletionNotification for HitTrackPlayer {
    fn set_completion_notification(&self, f: Option<Rc<dyn SndCompletionFunctionObject>>) -> bool {
        let old = std::mem::replace(&mut *self.completion.borrow_mut(), f);
        drop(old);
        true
    }
    fn stop_completion_notification(&self) -> bool {
        let old = self.completion.borrow_mut().take();
        drop(old);
        true
    }
    fn estimate_remaining_play_time(&self) -> i32 {
        0
    }
}

impl SndInterface for HitTrackPlayer {
    fn query_completion_notification(self: Rc<Self>) -> Option<Rc<dyn SndCompletionNotification>> {
        Some(self)
    }
    fn query_snd3d(self: Rc<Self>) -> Option<Rc<dyn Snd3D>> {
        Some(self)
    }
    fn query_register_set(self: Rc<Self>) -> Option<Rc<dyn SndRegisterSet>> {
        Some(self)
    }
    fn query_update_target(self: Rc<Self>) -> Option<Rc<dyn SndUpdateTarget>> {
        Some(self)
    }
    fn query_track_player(self: Rc<Self>) -> Option<Rc<crate::hitman::HitTrackPlayer>> {
        Some(self)
    }
    fn init(&self) -> bool {
        true
    }
    /// Shutdown: the patch's Shutdown, then both patch pointers released.
    fn shutdown(&self) -> bool {
        if let Some(s) = self.patch_sound() {
            s.shutdown();
        }
        let a = self.patch_regs.borrow_mut().take();
        drop(a);
        let b = self.patch_snd.borrow_mut().take();
        drop(b);
        true
    }
    /// Forwards to the four-argument play with the volume and zeros for the rest; the looped and dup arguments are unused.
    fn play(&self, volume: i32, _looped: bool, _dup: SndDup) -> bool {
        self.play_args(volume, 0, 0, 0)
    }
    fn play_args(&self, a: i32, b: i32, c: i32, d: i32) -> bool {
        if self.is_playing() {
            if self.get_register_val(regs::RESTART) == 0 {
                return true;
            }
            self.kill();
        }
        self.set_register_val(regs::PLAY_ARG1, a, true);
        self.set_register_val(regs::PLAY_ARG2, b, true);
        self.set_register_val(regs::PLAY_ARG3, c, true);
        self.set_register_val(regs::PLAY_ARG4, d, true);
        match self.get_register_val(regs::PLAY_ARGS_MODE) {
            1 => {
                self.set_register_val(regs::VOLUME, a, true);
                self.set_register_val(regs::PAN, b, true);
            }
            2 => {
                self.set_register_val(regs::GAME_OBJECT_ID, a, true);
            }
            3 => {
                self.set_register_val(regs::GAME_OBJECT_ID, a, true);
                self.set_register_val(regs::VOLUME, b, true);
                self.set_register_val(regs::PAN, c, true);
            }
            4 => {
                self.set_register_val(regs::POS_X, a, true);
                self.set_register_val(regs::POS_Y, b, true);
                self.set_register_val(regs::POS_Z, c, true);
            }
            5 => {
                self.set_register_val(regs::GAME_OBJECT_ID, a, true);
                self.set_register_val(regs::POS_X, b, true);
                self.set_register_val(regs::POS_Y, c, true);
                self.set_register_val(regs::POS_Z, d, true);
            }
            _ => {}
        }
        let ok = self.play_pause();
        let dep = self.get_register_val(regs::DEPENDENT_SOUND);
        if dep != 0 {
            self.start_snd_dependent(dep.cast_unsigned());
        }
        if !ok {
            return false;
        }
        SndInterface::unpause(self)
    }
    /// `IsPlaying`: running, or any dependent sound playing.
    fn is_playing(&self) -> bool {
        if self.st.borrow().running {
            return true;
        }
        let srcs = self.sources.borrow().clone();
        srcs.iter().any(|s| s.is_playing())
    }
    /// Stops the sources. With a playing patch and a fade-out time (and no fade already running), starts the fade-out and kills the track when it ends; otherwise kills immediately.
    fn stop(&self) -> bool {
        let srcs = self.sources.borrow().clone();
        for s in &srcs {
            s.stop();
        }
        if !self.is_playing() {
            return true;
        }
        if self.patch_regs.borrow().is_some() {
            let playing = self.patch_sound().is_some_and(|s| s.is_playing());
            if playing
                && self.get_register_val(regs::FADE_OUT_TIME) != 0
                && self.get_register_val(regs::FADE_ACTIVE) == 0
            {
                self.set_register_val(regs::FADE_REGISTER, regs::FADE_VOLUME, true);
                self.set_register_val(regs::FADE_TARGET, 0, true);
                let t = self.get_register_val(regs::FADE_OUT_TIME).cast_unsigned();
                let v = (self.get_register_val(regs::FADE_VOLUME).wrapping_mul(1000).cast_unsigned()) / t;
                self.set_register_val(regs::FADE_RATE, v.cast_signed(), true);
                if self.get_register_val(regs::FADE_RATE) != 0 {
                    self.set_register_val(regs::FADE_ACTIVE, 1, false);
                }
                self.st.borrow_mut().kill_when_fade_done = true;
                return true;
            }
        }
        self.kill();
        true
    }
    fn kill(&self) -> bool {
        loop {
            let front = self.sources.borrow().first().cloned();
            let Some(f) = front else { break };
            f.kill();
            let mut l = self.sources.borrow_mut();
            if !l.is_empty() {
                l.remove(0);
            }
        }
        if self.patch_regs.borrow().is_some() {
            if let Some(s) = self.patch_sound() {
                s.stop();
            }
            if self.patch_regs.borrow().is_some()
                && let Some(s) = self.patch_sound()
            {
                s.kill();
            }
        }
        self.set_register_val(regs::FADE_ACTIVE, 0, false);
        self.st.borrow_mut().kill_when_fade_done = false;
        let t = self.target.borrow_mut().take();
        drop(t);
        let s = self.start.borrow().clone();
        *self.pc.borrow_mut() = s;
        self.st.borrow_mut().wait = 0;
        self.add_ref();
        if let Some(sys) = com::snd_sys() {
            sys.unregister_target(&(self.me() as Rc<dyn SndUpdateTarget>));
        }
        self.call_stack.borrow_mut().clear();
        let me_snd = self.as_snd();
        if let Some(hm) = super::hm() {
            hm.duck_map_set_sndob_pri(&me_snd, 0);
        }
        let c = self.completion.borrow().clone();
        if let Some(c) = c {
            c.do_completion_function(Some(me_snd));
        }
        self.set_register_val(regs::PLAYING, 0, false);
        if self.st.borrow().running {
            self.st.borrow_mut().running = false;
            self.release();
        }
        self.release();
        true
    }
    fn stop_all_instances(&self) -> bool {
        false
    }
    fn get_use_count(&self) -> i32 {
        0
    }
    fn get_id(&self) -> u32 {
        self.st.borrow().id
    }
    fn set_id(&self, id: u32) {
        self.st.borrow_mut().id = id;
    }
    /// Load: the first Load loads the patch.
    fn load(&self) -> bool {
        let n = self.st.borrow().load_count;
        self.st.borrow_mut().load_count = n + 1;
        if n != 0 || self.patch_regs.borrow().is_none() {
            return true;
        }
        if let Some(s) = self.patch_sound() {
            s.load();
        }
        true
    }
    fn unload(&self) -> bool {
        let n = self.st.borrow().load_count - 1;
        self.st.borrow_mut().load_count = n;
        if n != 0 || self.patch_regs.borrow().is_none() {
            return true;
        }
        if let Some(s) = self.patch_sound() {
            s.unload();
        }
        true
    }
    fn is_loaded(&self) -> bool {
        self.st.borrow().load_count != 0
    }
    fn pause(&self, b: bool) -> bool {
        self.st.borrow_mut().paused = true;
        let srcs = self.sources.borrow().clone();
        for s in &srcs {
            s.pause(b);
        }
        if !self.is_playing() {
            return true;
        }
        if b && self.patch_regs.borrow().is_some()
            && let Some(s) = self.patch_sound()
        {
            s.pause(true);
        }
        if let Some(sys) = com::snd_sys() {
            sys.unregister_target(&(self.me() as Rc<dyn SndUpdateTarget>));
        }
        true
    }
    /// Resumes, runs `HandleTimerCallback(0)`, and registers with the sound system's 20 ms list while playing.
    fn unpause(&self) -> bool {
        self.st.borrow_mut().paused = false;
        let srcs = self.sources.borrow().clone();
        for s in &srcs {
            s.unpause();
        }
        if self.patch_regs.borrow().is_some()
            && let Some(s) = self.patch_sound()
            && s.is_paused()
        {
            s.unpause();
        }
        self.handle_timer_callback(0);
        if self.is_playing()
            && let Some(sys) = com::snd_sys()
        {
            sys.register_target(self.me() as Rc<dyn SndUpdateTarget>, 20);
        }
        !self.get_error_condition()
    }
    fn is_paused(&self) -> bool {
        self.st.borrow().paused
    }
    fn get_volume(&self) -> i32 {
        self.get_register_val(21)
    }
    fn set_volume(&self, v: i32) -> bool {
        self.set_register_val(21, v, false)
    }
    fn fade_volume(&self, _f: i32, _t: i32, _ms: u32, _e: bool) -> bool {
        false
    }
    fn is_fading(&self) -> bool {
        self.get_register_val(42) != 0
    }
    fn get_pan(&self) -> i32 {
        self.get_register_val(22)
    }
    fn set_pan(&self, p: i32) -> bool {
        self.set_register_val(22, p, false)
    }
    fn get_frequency(&self) -> i32 {
        self.get_register_val(23)
    }
    /// `SetFrequency`: the register, then the patch's.
    fn set_frequency(&self, f: i32) -> bool {
        self.set_register_val(regs::FREQUENCY, f, false);
        match self.patch_regs.borrow().clone() {
            Some(p) => p.set_register_val(regs::FREQUENCY, f, false),
            None => true,
        }
    }
    /// `GetOriginalFrequency`: register 73 (legacy table entry 0: the raw id 73).
    fn get_original_frequency(&self) -> i32 {
        self.get_register_val(73)
    }
    fn set_effects_type(&self, _t: i32, _x: u32) -> bool {
        false
    }
    fn set_effects_level(&self, _l: i32, _x: u32) -> bool {
        false
    }
    fn get_sound_priority(&self) -> i32 {
        self.get_register_val(19)
    }
    fn set_sound_priority(&self, p: i32) {
        self.set_register_val(19, p, false);
    }
    fn set_name(&self, name: &str) -> bool {
        self.st.borrow_mut().name = name.to_string();
        true
    }
    fn get_name(&self) -> Option<String> {
        Some(self.st.borrow().name.clone())
    }
    fn set_sound_file(&self, _p: &str, _s: SndStreamingType) -> bool {
        false
    }
}

impl HitTrackPlayer {
    /// SetPitch(int): legacy register 23.
    pub fn set_pitch(&self, v: i32) -> bool {
        self.set_register_val(23, v, false)
    }
    /// SetEffectsType(int) / SetEffectsLevel(int): legacy 25 / 26.
    pub fn set_effects_type_reg(&self, v: i32) -> bool {
        self.set_register_val(25, v, false)
    }
    pub fn set_effects_level_reg(&self, v: i32) -> bool {
        self.set_register_val(26, v, false)
    }
    /// `SetDataSource`: 0.
    pub fn set_data_source(&self, _ds: Option<Rc<dyn SndDataSource>>, _t: SndStreamingType) -> bool {
        false
    }
}

impl Snd3D for HitTrackPlayer {
    fn as_igzsnd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn get_position(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        *x = self.get_register_val(regs::POS_X).to_f32_lossy();
        *y = self.get_register_val(regs::POS_Y).to_f32_lossy();
        *z = self.get_register_val(regs::POS_Z).to_f32_lossy();
    }
    /// `SetPosition`: the three registers, then returns `SetRegisterVal` of
    /// the 3D flag (-3402385) to 0.
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        self.set_register_val(regs::POS_X, cvtt_f32_i32(x), false);
        self.set_register_val(regs::POS_Y, cvtt_f32_i32(y), false);
        self.set_register_val(regs::POS_Z, cvtt_f32_i32(z), false);
        self.set_register_val(regs::IS_3D, 0, false)
    }
    fn get_velocity(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_velocity(&self, _x: f32, _y: f32, _z: f32) -> bool {
        false
    }
    fn get_all(&self, _a: &mut f32, _b: &mut f32, _c: &mut f32, _d: &mut f32, _e: &mut f32, _f: &mut f32) {}
    fn set_all(&self, _a: f32, _b: f32, _c: f32, _d: f32, _e: f32, _f: f32) -> bool {
        false
    }
    fn set_power(&self, _p: u32) {}
    fn get_minimum_distance(&self, _d: &mut f32) {}
    fn set_minimum_distance(&self, _d: f32) -> bool {
        false
    }
    fn get_maximum_distance(&self, _d: &mut f32) {}
    fn set_maximum_distance(&self, _d: f32) -> bool {
        false
    }
    fn set_head_relative(&self, _b: bool) -> bool {
        false
    }
    fn get_head_relative(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A running track whose code is `jump 0`, an endless loop with no wait.
    fn looping_track() -> Rc<HitTrackPlayer> {
        let t = HitTrackPlayer::new();
        let mut code = vec![12u8];
        code.extend_from_slice(&0i32.to_le_bytes());
        t.set_code(Rc::from(code.into_boxed_slice()), 0);
        t.set_running_for_test(true);
        t
    }

    /// Behaviour: a track that never waits is stopped after its instruction budget, even with no HitMan.
    /// Why: a modded track looping on itself would otherwise hang the main thread forever.
    #[test]
    fn endless_loop_without_wait_is_stopped() {
        let t = looping_track();
        t.handle_timer_callback(10);
        assert!(!t.st.borrow().running);
        assert!(t.self_refs.borrow().is_empty());
    }

    /// Behaviour: starting a track that already runs does not add a second self-reference.
    /// Why: a stop releases one reference, so a second one would keep the track alive forever.
    #[test]
    fn replaying_a_running_track_keeps_one_self_reference() {
        let t = looping_track();
        assert_eq!(t.self_refs.borrow().len(), 1);
        t.play_pause();
        t.play_pause();
        assert!(t.self_refs.borrow().len() <= 1);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<HitTrackPlayerState>();
    }

    #[test]
    fn default_state_is_idle() {
        let st = HitTrackPlayerState::new();
        assert!(st.name.is_empty() && st.source_ids.is_empty());
        assert_eq!((st.id, st.load_count, st.wait, st.note_ticks, st.patch_id), (0, 0, 0, 0, 0));
        assert!(!st.running && !st.paused && !st.error_condition && !st.kill_when_fade_done);
        assert!(!st.flag_zero && !st.flag_greater && !st.flag_less);
    }

    #[test]
    fn name_and_flags_round_trip_without_borrow_panics() {
        let t = HitTrackPlayer::new();
        assert!(t.st.borrow().name.is_empty());
        {
            let mut st = t.st.borrow_mut();
            st.name = "track".to_string();
            st.flag_zero = true;
        }
        assert_eq!(t.st.borrow().name, "track");
        assert!(t.st.borrow().flag_zero);
    }
}
