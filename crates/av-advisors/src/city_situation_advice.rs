//! Situation advice: an advice whose Lua table entry ("advices"[i]) describes a city situation (mission).
//! It embeds the base advice. Its fields are read by `init` and `update_situation_fields`, and its texts are read on demand through a Lua reference to the table.
//! The string scratch buffers are thread-local cells; the getters return a copy of the string as `EngineString`.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int};
use std::rc::{Rc, Weak};

use av_iface::*;

use ::av_lib::lua_help::{LuaHelp, LuaTableRef};
use ::av_lib::sl_string::SLString;

use crate::advice::{Advice, AdviceVirt};
use crate::advisor_system::cvttsd2si_low32;
use crate::advisors_helper::ADVString;
use framework::cast::*;

/// Returns the class ID (CLSID) identifying city situation advices.
pub const CLSID_CITY_SITUATION_ADVICE: u32 = 0x8be3_753b;

/// Bits of the situation flags field (a u32 read by `GetSituationFlags`; the masks used by Init and
/// `UpdateSituationFields`).
pub const SITUATION_CREATE_TARGET: u32 = 0x1;
pub const SITUATION_EVADE: u32 = 0x2;
pub const SITUATION_TARGET_SEQUENCE: u32 = 0x4;
pub const SITUATION_SERVICE_MISSION: u32 = 0x8;
pub const SITUATION_USE_LOT_BOUNDARY: u32 = 0x10;
pub const SITUATION_MYSIM_MISSION: u32 = 0x20;
pub const SITUATION_TRAINING_MISSION: u32 = 0x40;
pub const SITUATION_PURSUIT_MISSION: u32 = 0x80;
/// `init` sets the `always_create_target` flag.
pub const SITUATION_ALWAYS_CREATE_TARGET: u32 = 0x100;

/// LTEXT group of the advisor strings (`cSLString(0x6a231ea4, ...)`).
const ADV_TEXT_GROUP: u32 = 0x6a23_1ea4;
/// `GetSuccessConditionText`: instance per condition 1..5 (`d_100a28660`, read from the binary at
/// file offset 0xa28660). Condition 4 is masked out by `0x17 >> (c-1)`.
const SUCCESS_CONDITION_TEXT: [u32; 5] = [0x0c2b_d5fb, 0x2c2b_d613, 0x0c2b_d605, 0x0c2b_d5fb, 0x8c2b_d60a];
/// `GetTextMessage`: the evil-twin format string (`cSLString(0x6a231ea4, 0x2c10ad8c, false)`).
const EVIL_TWIN_TEXT: u32 = 0x2c10_ad8c;
/// `GetTextMessage`: the 16-byte short string built inline (immediates 0x73626e26 0x423c3b70
/// 0x6e264552 0x3b707362, length 16).
const EVIL_TWIN_SEPARATOR: &str = "&nbsp;<BR>&nbsp;";

thread_local! {
    /// Scratch string for `read_string_from_table`.
    static STRING: RefCell<ADVString> = RefCell::new(ADVString { base: SLString::new() });
    /// Scratch string for the full message text built by `get_text_message`.
    static FULL_TEXT: RefCell<ADVString> = RefCell::new(ADVString { base: SLString::new() });
    /// Scratch string returned by `get_progress_text`.
    static RET_STRING: RefCell<ADVString> = RefCell::new(ADVString { base: SLString::new() });
}

fn copy_of(s: &'static std::thread::LocalKey<RefCell<ADVString>>) -> EngineString {
    s.with(|s| EngineString::from_str(s.borrow().base.string.as_str()))
}

/// Begins iterating over a Lua table reference.
fn table_ref_begin(t: &mut LuaTableRef) {
    t.begin();
}

/// Advances iteration over a Lua table reference.
fn table_ref_next(t: &mut LuaTableRef) {
    t.next();
}

/// The format comes from an LTEXT resource, so it is formatted with the C library's `snprintf`, as `get_text_message` does.
fn sprintf_int(fmt: &str, v: i32) -> String {
    unsafe extern "C" {
        fn snprintf(buf: *mut c_char, n: usize, fmt: *const c_char, ...) -> c_int;
    }
    let Ok(cfmt) = CString::new(fmt) else { return String::new() };
    let mut buf = vec![0 as c_char; 4096];
    // SAFETY: buffer of 4096 bytes, NUL-terminated format; the extra args match the original's.
    unsafe { snprintf(buf.as_mut_ptr(), buf.len(), cfmt.as_ptr(), v as c_int, cfmt.as_ptr()) };
    // SAFETY: snprintf NUL-terminates inside the buffer.
    unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned()
}

/// City situation advice: implements the situation advice interface and embeds the base advice.
pub struct CitySituationAdvice {
    me: Weak<CitySituationAdvice>,
    /// The base advice object that this situation is built on.
    pub base: Advice,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<CitySituationAdviceState>,
    /// A list of unsigned integers.
    pub automata_groups: RefCell<Vec<u32>>,
    /// A list of unsigned integers.
    pub target_groups: RefCell<Vec<u32>>,
    /// A list of unsigned integers.
    pub target_sequence: RefCell<Vec<u32>>,
    pub reward_guid: Cell<u32>,
    /// A list of unsigned integers.
    pub evade_list: RefCell<Vec<u32>>,
    /// A list of unsigned 16-bit points, appended to at the back and walked forward.
    pub cell_coverage_list: RefCell<Vec<GridPoint<u16>>>,
    /// The effect string applied on success.
    pub success_effect: RefCell<EngineString>,
    /// The effect string applied on failure.
    pub failure_effect: RefCell<EngineString>,
}

/// Plain-data members of [`CitySituationAdvice`].
#[derive(Clone, Debug)]
pub(crate) struct CitySituationAdviceState {
    pub(crate) success_condition: i32,
    pub(crate) time_limit: f32,
    pub(crate) success_distance: f32,
    pub(crate) min_target_distance: f32,
    pub(crate) max_target_distance: f32,
    pub(crate) success_timeout: f32,
    pub(crate) delay_after_disabled: f32,
    /// Situation flags, stored as a u32 across two bytes.
    pub(crate) situation_flags: u32,
    pub(crate) evil_twin_guid: u32,
    pub(crate) active_radius: f32,
    pub(crate) evade_distance: f32,
    pub(crate) evade_timeout: f32,
    pub(crate) coverage_type: i32,
    pub(crate) coverage_zone: i32,
    pub(crate) coverage_occupant_group: u32,
    pub(crate) coverage_network_type: u32,
    /// A rectangle of unsigned 16-bit coordinates.
    pub(crate) coverage_rect: GridRect<u16>,
    pub(crate) coverage_cells_min: u32,
    pub(crate) coverage_cells_max: u32,
    pub(crate) coverage_success_count: u32,
    pub(crate) coverage_success_pct: f32,
    pub(crate) success_aura_radius: f32,
    pub(crate) success_aura_magnitude: f32,
    pub(crate) success_money: i32,
    pub(crate) failure_aura_radius: f32,
    pub(crate) failure_aura_magnitude: f32,
    pub(crate) failure_money: i32,
    /// Lua reference of the "advices" entry (-2: none).
    pub(crate) script_table_ref: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<CitySituationAdviceState>();
};

plain_state_accessors!(CitySituationAdvice, st, {
    success_condition / put_success_condition: i32,
    time_limit / put_time_limit: f32,
    success_distance / put_success_distance: f32,
    min_target_distance / put_min_target_distance: f32,
    max_target_distance / put_max_target_distance: f32,
    success_timeout / put_success_timeout: f32,
    delay_after_disabled / put_delay_after_disabled: f32,
    /// Situation flags, stored as a u32 across two bytes.
    situation_flags / put_situation_flags: u32,
    evil_twin_guid / put_evil_twin_guid: u32,
    active_radius / put_active_radius: f32,
    evade_distance / put_evade_distance: f32,
    evade_timeout / put_evade_timeout: f32,
    coverage_type / put_coverage_type: i32,
    coverage_zone / put_coverage_zone: i32,
    coverage_occupant_group / put_coverage_occupant_group: u32,
    coverage_network_type / put_coverage_network_type: u32,
    /// A rectangle of unsigned 16-bit coordinates.
    coverage_rect / put_coverage_rect: GridRect<u16>,
    coverage_cells_min / put_coverage_cells_min: u32,
    coverage_cells_max / put_coverage_cells_max: u32,
    coverage_success_count / put_coverage_success_count: u32,
    coverage_success_pct / put_coverage_success_pct: f32,
    success_aura_radius / put_success_aura_radius: f32,
    success_aura_magnitude / put_success_aura_magnitude: f32,
    success_money / put_success_money: i32,
    failure_aura_radius / put_failure_aura_radius: f32,
    failure_aura_magnitude / put_failure_aura_magnitude: f32,
    failure_money / put_failure_money: i32,
    /// Lua reference of the "advices" entry (-2: none).
    script_table_ref / put_script_table_ref: i32,
});

impl CitySituationAdvice {
    /// Starts with success condition 1, time limit 0, success distance 16, min and max target distance 0, and reference -2.
    /// Flag and parameter fields and both strings are zeroed. Members without an explicit default start at 0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let v: Weak<dyn AdviceVirt> = me.clone();
            Self {
                me: me.clone(),
                base: Advice::with_vthis(v),
                st: RefCell::new(CitySituationAdviceState {
                    success_condition: 1,
                    time_limit: 0.0,
                    success_distance: 16.0,
                    min_target_distance: 0.0,
                    max_target_distance: 0.0,
                    success_timeout: 0.0,
                    delay_after_disabled: 0.0,
                    situation_flags: 0,
                    evil_twin_guid: 0,
                    active_radius: 0.0,
                    evade_distance: 0.0,
                    evade_timeout: 0.0,
                    coverage_type: 0,
                    coverage_zone: 0,
                    coverage_occupant_group: 0,
                    coverage_network_type: 0,
                    coverage_rect: GridRect::default(),
                    coverage_cells_min: 0,
                    coverage_cells_max: 0,
                    coverage_success_count: 0,
                    coverage_success_pct: 0.0,
                    success_aura_radius: 0.0,
                    success_aura_magnitude: 0.0,
                    success_money: 0,
                    failure_aura_radius: 0.0,
                    failure_aura_magnitude: 0.0,
                    failure_money: 0,
                    script_table_ref: -2,
                }),
                automata_groups: RefCell::new(Vec::new()),
                target_groups: RefCell::new(Vec::new()),
                target_sequence: RefCell::new(Vec::new()),
                reward_guid: Cell::new(0),
                evade_list: RefCell::new(Vec::new()),
                cell_coverage_list: RefCell::new(Vec::new()),
                success_effect: RefCell::new(EngineString::new()),
                failure_effect: RefCell::new(EngineString::new()),
            }
        })
    }

    fn me_rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4CitySituationAdvice: object alive")
    }

    /// `push_back(unsigned(long(ToNumber(-1))))` of Init's "not a table" branches.
    fn push_number(lua: &dyn LuaInterface, v: &RefCell<Vec<u32>>) {
        if lua.is_number(-1) {
            let n = cvttsd2si_low32(lua.to_number(-1)).cast_unsigned();
            v.borrow_mut().push(n);
        }
    }

    /// Reads the situation's fields from the Lua table.
    /// Known bugs kept as-is: the number form of "`target_sequence`" is pushed to the target groups and its field is never popped; on success the context advice pushed here is not popped, and only the failure path pops it.
    pub fn init(&self, index: i32) -> bool {
        let r = self.base.init(index);
        self.base.set_flags(0x2000, true);
        let Some(lua) = ctx().try_lua() else { return false };
        let sys = ctx().advisor_system();
        let me: Rc<dyn AdviceInterface> = self.me_rc();
        sys.push_context_advice(Some(&me));
        let top = lua.get_top();
        lua.get_global("advices");
        lua.push_number(f64::from(self.base.index()));
        lua.get_table(-2);
        if !lua.is_table(-1) {
            lua.set_top(top);
            sys.pop_context_advice();
            return false;
        }
        let t = lua.get_top();
        lua.push_value(t);
        self.put_script_table_ref(lua.ref_(1));
        let l = lua.as_ref();
        if LuaHelp::get_field(l, "automata_list", t) {
            if l.is_table(-1) {
                LuaHelp::read_table_as_array_u32(l, &mut self.automata_groups.borrow_mut(), -1);
            } else {
                Self::push_number(l, &self.automata_groups);
            }
            l.pop(1);
        }
        if LuaHelp::get_field(l, "target_list", t) {
            if l.is_table(-1) {
                LuaHelp::read_table_as_array_u32(l, &mut self.target_groups.borrow_mut(), -1);
            } else {
                Self::push_number(l, &self.target_groups);
            }
            l.pop(1);
        }
        if LuaHelp::get_field(l, "target_sequence", t) {
            self.put_situation_flags(self.situation_flags() | SITUATION_TARGET_SEQUENCE);
            if l.is_table(-1) {
                let mut seq = self.target_sequence.borrow_mut();
                LuaHelp::read_table_as_array_u32(l, &mut seq, -1);
                // Erases every 0 from the sequence in place.
                seq.retain(|&g| g != 0);
            } else {
                Self::push_number(l, &self.target_groups);
            }
        }
        let mut b = false;
        LuaHelp::read_table_field_bool(l, "create_target", &mut b, t);
        if b {
            self.put_situation_flags(self.situation_flags() | SITUATION_CREATE_TARGET);
        }
        let mut b = false;
        LuaHelp::read_table_field_bool(l, "always_create_target", &mut b, t);
        if b {
            self.put_situation_flags(self.situation_flags() | SITUATION_ALWAYS_CREATE_TARGET);
        }
        let mut b = false;
        LuaHelp::read_table_field_bool(l, "training_mission", &mut b, t);
        if b {
            self.put_situation_flags(self.situation_flags() | SITUATION_TRAINING_MISSION);
        }
        // Virtual method; no subclass overrides it.
        self.update_situation_fields();
        lua.set_top(top);
        r
    }

    fn read_f32(l: &dyn LuaInterface, name: &str, cur: f32, t: i32) -> f32 {
        let mut v = cur;
        LuaHelp::read_table_field_f32(l, name, &mut v, t);
        v
    }

    fn read_u32(l: &dyn LuaInterface, name: &str, cur: u32, t: i32) -> u32 {
        let mut v = cur;
        LuaHelp::read_table_field_u32(l, name, &mut v, t);
        v
    }

    fn read_i32(l: &dyn LuaInterface, name: &str, cur: i32, t: i32) -> i32 {
        let mut v = cur;
        LuaHelp::read_table_field_i32(l, name, &mut v, t);
        v
    }

    fn read_string(l: &dyn LuaInterface, name: &str, c: &RefCell<EngineString>, t: i32) {
        let mut v = c.borrow().as_str().to_string();
        LuaHelp::read_table_field_string(l, name, &mut v, t);
        *c.borrow_mut() = EngineString::from_str(&v);
    }

    fn read_flag(&self, l: &dyn LuaInterface, name: &str, mask: u32, t: i32) -> bool {
        let mut b = false;
        LuaHelp::read_table_field_bool(l, name, &mut b, t);
        if b {
            self.put_situation_flags(self.situation_flags() | mask);
        }
        b
    }

    /// Reads the situation fields from the Lua table. "`evade_list`" and "`coverage_rect`" are left on the Lua stack (not popped); `SetTop` restores the stack height.
    pub fn update_situation_fields(&self) {
        let Some(lua) = ctx().try_lua() else { return };
        if self.script_table_ref() == -2 {
            return;
        }
        let l = lua.as_ref();
        let top = l.get_top();
        l.get_ref(self.script_table_ref());
        let t = l.get_top();
        let mut c = 0u32;
        LuaHelp::read_table_field_u32(l, "condition", &mut c, t);
        self.put_success_condition(c.cast_signed());
        self.put_time_limit(Self::read_f32(l, "time_limit", self.time_limit(), t));
        self.put_success_distance(Self::read_f32(l, "success_distance", self.success_distance(), t));
        self.put_min_target_distance(Self::read_f32(l, "min_target_distance", self.min_target_distance(), t));
        self.put_max_target_distance(Self::read_f32(l, "max_target_distance", self.max_target_distance(), t));
        self.put_success_timeout(Self::read_f32(l, "success_timeout", self.success_timeout(), t));
        self.put_delay_after_disabled(Self::read_f32(l, "delay_after_disabled", self.delay_after_disabled(), t));
        self.put_active_radius(Self::read_f32(l, "active_radius", self.active_radius(), t));
        self.read_flag(l, "service_mission", SITUATION_SERVICE_MISSION, t);
        self.read_flag(l, "use_lot_boundary", SITUATION_USE_LOT_BOUNDARY, t);
        self.read_flag(l, "mysim_mission", SITUATION_MYSIM_MISSION, t);
        let pursuit = self.read_flag(l, "pursuit_mission", SITUATION_PURSUIT_MISSION, t);
        if LuaHelp::get_field(l, "evade_list", t) {
            if !pursuit {
                self.put_situation_flags(self.situation_flags() | SITUATION_EVADE);
            }
            LuaHelp::read_table_as_array_u32(l, &mut self.evade_list.borrow_mut(), -1);
            self.put_evade_distance(Self::read_f32(l, "evade_distance", self.evade_distance(), t));
            self.put_evade_timeout(Self::read_f32(l, "evade_timeout", self.evade_timeout(), t));
        }
        let mut ty = 0u32;
        LuaHelp::read_table_field_u32(l, "coverage_type", &mut ty, t);
        self.put_coverage_type(ty.cast_signed());
        match ty {
            1 => {
                let mut z = 0u32;
                LuaHelp::read_table_field_u32(l, "coverage_zone", &mut z, t);
                self.put_coverage_zone(z.cast_signed());
            }
            2 => self.put_coverage_occupant_group(Self::read_u32(l, "coverage_lot", self.coverage_occupant_group(), t)),
            3 => self.put_coverage_network_type(Self::read_u32(l, "coverage_network", self.coverage_network_type(), t)),
            4 => {
                self.put_coverage_rect(GridRect::default());
                let mut v: Vec<u32> = Vec::new();
                if LuaHelp::get_field(l, "coverage_rect", t) {
                    LuaHelp::read_table_as_array_u32(l, &mut v, -1);
                    if v.len() <= 3 {
                        v.resize(4, 0);
                    }
                    self.put_coverage_rect(GridRect {
                        x1: v[0].trunc::<u16>(),
                        y1: v[1].trunc::<u16>(),
                        x2: v[2].trunc::<u16>(),
                        y2: v[3].trunc::<u16>(),
                    });
                }
            }
            7 => {
                self.cell_coverage_list.borrow_mut().clear();
                if LuaHelp::get_field(l, "coverage_cells", t) {
                    let mut tr = LuaTableRef::new(lua.clone(), -1);
                    table_ref_begin(&mut tr);
                    while !tr.at_end {
                        if l.is_table(-1) {
                            let mut v: Vec<u32> = Vec::new();
                            LuaHelp::read_table_as_array_u32(l, &mut v, -1);
                            if v.len() >= 2 {
                                self.cell_coverage_list
                                    .borrow_mut()
                                    .push(GridPoint { x: v[0].trunc::<u16>(), y: v[1].trunc::<u16>() });
                            }
                        }
                        table_ref_next(&mut tr);
                    }
                    l.pop(1);
                }
            }
            _ => {}
        }
        self.put_coverage_cells_min(Self::read_u32(l, "coverage_cells_min", self.coverage_cells_min(), t));
        self.put_coverage_cells_max(Self::read_u32(l, "coverage_cells_max", self.coverage_cells_max(), t));
        self.put_coverage_success_count(Self::read_u32(l, "coverage_success_count", self.coverage_success_count(), t));
        let mut pct = 100.0f32;
        LuaHelp::read_table_field_f32(l, "coverage_success_pct", &mut pct, t);
        self.put_coverage_success_pct(pct * 0.01f32);
        self.put_evil_twin_guid(Self::read_u32(l, "evil_twin", self.evil_twin_guid(), t));
        self.reward_guid.set(Self::read_u32(l, "reward_guid", self.reward_guid.get(), t));
        self.put_success_aura_radius(Self::read_f32(l, "success_aura_radius", self.success_aura_radius(), t));
        self.put_success_aura_magnitude(Self::read_f32(l, "success_aura_magnitude", self.success_aura_magnitude(), t));
        Self::read_string(l, "success_effect", &self.success_effect, t);
        self.put_success_money(Self::read_i32(l, "success_money", self.success_money(), t));
        self.put_failure_aura_radius(Self::read_f32(l, "failure_aura_radius", self.failure_aura_radius(), t));
        self.put_failure_aura_magnitude(Self::read_f32(l, "failure_aura_magnitude", self.failure_aura_magnitude(), t));
        Self::read_string(l, "failure_effect", &self.failure_effect, t);
        self.put_failure_money(Self::read_i32(l, "failure_money", self.failure_money(), t));
        l.set_top(top);
    }

    pub fn shutdown(&self) -> bool {
        self.base.shutdown();
        let Some(lua) = ctx().try_lua() else { return true };
        if self.script_table_ref() == -2 {
            return true;
        }
        lua.unref(self.script_table_ref());
        self.put_script_table_ref(-2);
        true
    }

    /// Reads a string field from the Lua table into the scratch string and returns a copy.
    pub fn read_string_from_table(&self, name: &str) -> EngineString {
        STRING.with(|s| {
            let mut s = s.borrow_mut();
            s.base.string = EngineString::new();
            if self.script_table_ref() == -2 {
                return;
            }
            let Some(lua) = ctx().try_lua() else { return };
            let top = lua.get_top();
            lua.get_ref(self.script_table_ref());
            let t = lua.get_top();
            if t != top {
                let mut text = String::new();
                LuaHelp::read_table_field_string(lua.as_ref(), name, &mut text, t);
                s.from_script_text_len(&text, text.len().trunc::<u32>());
                if !s.base.load(true, true) {
                    s.base.string = EngineString::from_str(&text);
                    s.base.convert_tokens(None, true);
                }
            }
            lua.set_top(top);
        });
        copy_of(&STRING)
    }

    pub fn read_uint32_from_table(&self, name: &str) -> u32 {
        let mut v = 0u32;
        if self.script_table_ref() == -2 {
            return 0;
        }
        let Some(lua) = ctx().try_lua() else { return 0 };
        let top = lua.get_top();
        lua.get_ref(self.script_table_ref());
        let t = lua.get_top();
        if t != top {
            LuaHelp::read_table_field_u32(lua.as_ref(), name, &mut v, t);
        }
        lua.set_top(top);
        v
    }

    pub fn get_text_title(&self) -> EngineString {
        self.read_string_from_table("title")
    }

    /// Returns the "message" text. If the evil twin advice (looked up by GUID from this advice's advisor) triggers, appends "&nbsp;<BR>&nbsp;" and the formatted LTEXT line for that GUID, with tokens converted.
    pub fn get_text_message(&self) -> EngineString {
        let msg = self.read_string_from_table("message").as_str().to_string();
        let full = self.evil_twin_text(&msg).unwrap_or(msg);
        FULL_TEXT.with(|s| s.borrow_mut().base.string = EngineString::from_str(&full));
        copy_of(&FULL_TEXT)
    }

    fn evil_twin_text(&self, msg: &str) -> Option<String> {
        let guid = self.evil_twin_guid().cast_signed();
        if guid == 0 {
            return None;
        }
        // Gets the advisor ID from the base advice object.
        let advisor_id = AdviceInterface::get_advisor_id(&self.base);
        let sys = ctx().try_advisor_system()?;
        let advisor = sys.get_advisor(advisor_id)?;
        let advice = advisor.get_advice_by_guid(guid)?;
        if !advice.get_trigger() {
            return None;
        }
        let fmt = SLString::from_ids(ADV_TEXT_GROUP, EVIL_TWIN_TEXT, false);
        let mut twin = SLString::new();
        twin.string = EngineString::from_str(&sprintf_int(fmt.string.as_str(), guid));
        twin.convert_tokens(None, true);
        Some(format!("{msg}{EVIL_TWIN_SEPARATOR}{}", twin.string.as_str()))
    }

    /// Returns entry n-1 of "`progress_text`" (the first entry when n is out of range). The field is not popped from the Lua stack.
    pub fn get_progress_text(&self, n: u16) -> EngineString {
        RET_STRING.with(|s| {
            let mut s = s.borrow_mut();
            s.base.string = EngineString::new();
            if n == 0 || self.script_table_ref() == -2 {
                return;
            }
            let Some(lua) = ctx().try_lua() else { return };
            let l = lua.as_ref();
            let top = l.get_top();
            l.get_ref(self.script_table_ref());
            let t = l.get_top();
            if t != top && LuaHelp::get_field(l, "progress_text", t) {
                let mut v: Vec<String> = Vec::new();
                LuaHelp::read_table_as_array_string(l, &mut v, -1);
                let want = n.wrapping_sub(1) as usize;
                let i = if v.len() > want { want } else { 0 };
                if v.len() > i {
                    let text = v[i].clone();
                    s.from_script_text_len(&text, text.len().trunc::<u32>());
                    if !s.base.load(true, true) {
                        s.base.string = EngineString::from_str(&text);
                        s.base.convert_tokens(None, true);
                    }
                }
            }
            l.set_top(top);
        });
        copy_of(&RET_STRING)
    }
}

// Drop releases the strings, the list and the four vectors; the embedded base advice is dropped afterwards.

impl Object for CitySituationAdvice {
    // Answers the situation advice interface ID by returning this object; any other interface is delegated to the embedded base advice.
    // AddRef and Release come from the base advice and have no side effect.
    framework::interfaces! { CitySituationAdvice {
        dyn CitySituationAdviceInterface,
        dyn Serializable,
        dyn AdviceInterface,
        dyn Object,
    } }
}

impl AdviceInterface for CitySituationAdvice {
    fn as_serializable(&self) -> Option<Rc<dyn Serializable>> {
        self.me.upgrade().map(|m| m as Rc<dyn Serializable>)
    }
    fn as_city_situation_advice(&self) -> Option<Rc<dyn CitySituationAdviceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn CitySituationAdviceInterface>)
    }
    fn init(&self, index: i32) -> bool {
        CitySituationAdvice::init(self, index)
    }
    fn shutdown(&self) -> bool {
        CitySituationAdvice::shutdown(self)
    }
    fn clone(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.base.clone_advice()
    }
    fn get_mood(&self) -> i32 {
        AdviceInterface::get_mood(&self.base)
    }
    fn get_priority(&self) -> i32 {
        AdviceInterface::get_priority(&self.base)
    }
    /// Delegates to the base advice's trigger check.
    fn get_trigger(&self) -> bool {
        self.base.get_trigger()
    }
    fn get_trigger_string(&self) -> EngineString {
        AdviceInterface::get_trigger_string(&self.base)
    }
    fn get_guid(&self) -> i32 {
        AdviceInterface::get_guid(&self.base)
    }
    fn get_advisor_id(&self) -> i32 {
        AdviceInterface::get_advisor_id(&self.base)
    }
    fn set_advisor_id(&self, advisor_id: i32) {
        AdviceInterface::set_advisor_id(&self.base, advisor_id);
    }
    fn get_session_id(&self) -> i32 {
        AdviceInterface::get_session_id(&self.base)
    }
    framework::delegate! { to self.base;
        fn set_flags(&self, value: i32, enabled: bool) -> bool;
        fn check_flags(&self, flags: i32) -> bool;
    }
    fn get_frequency_in_days(&self) -> i32 {
        AdviceInterface::get_frequency_in_days(&self.base)
    }
    fn get_time_out_in_days(&self) -> i32 {
        AdviceInterface::get_time_out_in_days(&self.base)
    }
    fn get_text_title(&self) -> EngineString {
        CitySituationAdvice::get_text_title(self)
    }
    fn get_text_title_guid(&self) -> i32 {
        self.base.get_text_title_guid()
    }
    fn get_text_message(&self) -> EngineString {
        CitySituationAdvice::get_text_message(self)
    }
    framework::delegate! { to self.base;
        fn get_text_message_guid(&self) -> i32;
        fn do_link(&self, link: &EngineString) -> bool;
        fn notify_global_effect_trigger_changed(&self);
        fn set_event_subject(&self, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool;
    }
    fn get_event_subject(&self) -> Option<Rc<dyn AdviceSubjectInterface>> {
        AdviceInterface::get_event_subject(&self.base)
    }
    fn get_event_id(&self) -> i32 {
        AdviceInterface::get_event_id(&self.base)
    }
    fn get_command_id(&self) -> i32 {
        AdviceInterface::get_command_id(&self.base)
    }
    fn update_text(&self) -> bool {
        AdviceInterface::update_text(&self.base)
    }
}

impl Serializable for CitySituationAdvice {
    framework::delegate! { to self.base;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
    }
    framework::gzclsid! {
        return CLSID_CITY_SITUATION_ADVICE
    }
}

impl AdviceVirt for CitySituationAdvice {
    fn advice(&self) -> &Advice {
        &self.base
    }
    framework::delegate! { to self.base;
        fn is_current(&self) -> bool;
        fn refresh_text(&self) -> bool;
    }
}

impl CitySituationAdviceInterface for CitySituationAdvice {
    /// Returns the embedded base advice.
    fn as_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        let me: Rc<dyn AdviceInterface> = self.me_rc();
        Some(me)
    }
    /// Returns the success condition field.
    fn get_success_condition(&self) -> i32 {
        self.success_condition()
    }
    /// For conditions 1, 2, 3 and 5 (mask 0x17) loads the LTEXT string, or `table[c-1]` from the Lua table, into `out`.
    fn get_success_condition_text(&self, out_text: &mut EngineString) -> bool {
        let c = self.success_condition().wrapping_sub(1).cast_unsigned();
        if c > 4 || (0x17u32 >> c) & 1 == 0 {
            return false;
        }
        let s = SLString::from_ids(ADV_TEXT_GROUP, SUCCESS_CONDITION_TEXT[c as usize], true);
        out_text.copy_from(&s.string);
        true
    }
    /// Returns the time limit field.
    fn get_time_limit(&self) -> f32 {
        self.time_limit()
    }
    /// Returns the success distance field.
    fn get_success_distance(&self) -> f32 {
        self.success_distance()
    }
    /// Returns the minimum target distance field.
    fn get_min_target_distance(&self) -> f32 {
        self.min_target_distance()
    }
    /// Returns the max target distance field when it is greater than 0; a NaN value falls through to the default.
    /// Otherwise returns `CellWidthX() * float(CellCountX())` of the current city, with `CellCountX` evaluated first.
    fn get_max_target_distance(&self) -> f32 {
        let v = self.max_target_distance();
        if v > 0.0 {
            return v;
        }
        let city = ctx().city();
        let n = city.cell_count_x().to_f32_lossy();
        city.cell_width_x() * n
    }
    /// Returns the success timeout field.
    fn get_success_timeout(&self) -> f32 {
        self.success_timeout()
    }
    /// Returns the delay-after-disabled field.
    fn get_delay_after_disabled(&self) -> f32 {
        self.delay_after_disabled()
    }
    /// Returns a copy of the automata groups list.
    fn get_automata_groups(&self) -> Vec<u32> {
        self.automata_groups.borrow().clone()
    }
    /// Returns a copy of the target groups list.
    fn get_target_groups(&self) -> Vec<u32> {
        self.target_groups.borrow().clone()
    }
    /// Returns the situation flags field.
    fn get_situation_flags(&self) -> i32 {
        self.situation_flags().cast_signed()
    }
    fn check_situation_flag(&self, flag_mask: u32) -> bool {
        self.situation_flags() & flag_mask != 0
    }
    /// Returns a copy of the stored target sequence.
    fn get_target_sequence(&self) -> Vec<u32> {
        self.target_sequence.borrow().clone()
    }
    /// Returns whether bit 4 is set.
    fn has_target_sequence(&self) -> bool {
        self.situation_flags() & SITUATION_TARGET_SEQUENCE != 0
    }
    /// Returns a copy of the stored evade list.
    fn get_evade_list(&self) -> Vec<u32> {
        self.evade_list.borrow().clone()
    }
    /// Returns true when the evade list is non-empty.
    fn has_evade_list(&self) -> bool {
        !self.evade_list.borrow().is_empty()
    }
    fn get_evade_distance(&self) -> f32 {
        self.evade_distance()
    }
    fn get_evade_timeout(&self) -> f32 {
        self.evade_timeout()
    }
    fn get_success_text(&self) -> EngineString {
        self.read_string_from_table("success_text")
    }
    fn get_failure_text(&self) -> EngineString {
        self.read_string_from_table("failure_text")
    }
    fn get_progress_text(&self, value: u16) -> EngineString {
        CitySituationAdvice::get_progress_text(self, value)
    }
    fn get_situation_image_id(&self) -> i32 {
        self.read_uint32_from_table("image").cast_signed()
    }
    fn get_success_image_id(&self) -> i32 {
        let v = self.read_uint32_from_table("success_image");
        if v != 0 {
            return v.cast_signed();
        }
        self.get_situation_image_id()
    }
    /// Falls back to `GetMood` when no success mood is set.
    fn get_success_mood(&self) -> i32 {
        let v = self.read_uint32_from_table("success_mood");
        if v != 0 {
            return v.cast_signed();
        }
        AdviceInterface::get_mood(&self.base)
    }
    fn get_failure_image_id(&self) -> i32 {
        let v = self.read_uint32_from_table("failure_image");
        if v != 0 {
            return v.cast_signed();
        }
        self.get_situation_image_id()
    }
    /// Falls back to `GetMood` when no failure mood is set.
    fn get_failure_mood(&self) -> i32 {
        let v = self.read_uint32_from_table("failure_mood");
        if v != 0 {
            return v.cast_signed();
        }
        AdviceInterface::get_mood(&self.base)
    }
    fn get_script_table_ref(&self) -> i32 {
        self.script_table_ref()
    }
    fn get_evil_twin_guid(&self) -> i32 {
        self.evil_twin_guid().cast_signed()
    }
    fn get_reward_guid(&self) -> i32 {
        self.reward_guid.get().cast_signed()
    }
    fn get_reward_progress_text(&self) -> EngineString {
        self.read_string_from_table("reward_progress_text")
    }
    fn get_reward_unlocked_text(&self) -> EngineString {
        self.read_string_from_table("reward_unlocked_text")
    }
    fn get_reward_unlocked_image_id(&self) -> i32 {
        let v = self.read_uint32_from_table("reward_unlocked_image");
        if v != 0 {
            return v.cast_signed();
        }
        self.get_success_image_id()
    }
    fn get_coverage_type(&self) -> i32 {
        self.coverage_type()
    }
    fn get_coverage_zone(&self) -> i32 {
        self.coverage_zone()
    }
    fn get_coverage_occupant_group(&self) -> i32 {
        self.coverage_occupant_group().cast_signed()
    }
    fn get_coverage_network_type(&self) -> i32 {
        self.coverage_network_type().cast_signed()
    }
    /// Returns a copy of the coverage rectangle.
    fn get_coverage_rect(&self) -> GridRect<u16> {
        self.coverage_rect()
    }
    /// Returns a copy of the list of coverage cells.
    fn get_cell_coverage_list(&self) -> Vec<GridPoint<u16>> {
        self.cell_coverage_list.borrow().clone()
    }
    fn get_coverage_cells_min(&self) -> i32 {
        self.coverage_cells_min().cast_signed()
    }
    fn get_coverage_cells_max(&self) -> i32 {
        self.coverage_cells_max().cast_signed()
    }
    fn get_coverage_success_count(&self) -> i32 {
        self.coverage_success_count().cast_signed()
    }
    fn get_coverage_success_pct(&self) -> f32 {
        self.coverage_success_pct()
    }
    fn get_success_aura(&self, out_radius: &mut f32, out_magnitude: &mut f32) -> bool {
        *out_radius = self.success_aura_radius();
        *out_magnitude = self.success_aura_magnitude();
        *out_radius > 0.0
    }
    fn get_success_effect_name(&self, out_name: &mut EngineString) -> bool {
        out_name.copy_from(&self.success_effect.borrow());
        out_name.strlen() != 0
    }
    /// The result is sign-extended to 64 bits.
    fn get_success_money(&self, out_money: &mut i64) -> bool {
        let v = self.success_money();
        *out_money = i64::from(v);
        v != 0
    }
    fn get_failure_aura(&self, out_radius: &mut f32, out_magnitude: &mut f32) -> bool {
        *out_radius = self.failure_aura_radius();
        *out_magnitude = self.failure_aura_magnitude();
        *out_radius > 0.0
    }
    fn get_failure_effect_name(&self, out_name: &mut EngineString) -> bool {
        out_name.copy_from(&self.failure_effect.borrow());
        out_name.strlen() != 0
    }
    /// The result is sign-extended to 64 bits.
    fn get_failure_money(&self, out_money: &mut i64) -> bool {
        let v = self.failure_money();
        *out_money = i64::from(v);
        v != 0
    }
    fn get_active_radius(&self) -> f32 {
        self.active_radius()
    }
    /// Tests `AsOccupant()->IsOccupantGroup(g)` for each automata group, in order.
    fn is_automaton_relevant(&self, automaton: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = automaton else { return false };
        let groups = self.automata_groups.borrow().clone();
        for g in groups {
            let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant");
            if occ.is_occupant_group(g) {
                return true;
            }
        }
        false
    }
    /// Returns false for an empty list; otherwise returns true if any automata group appears in `a0`.
    fn is_group_relevant(&self, groups: &[u32]) -> bool {
        if groups.is_empty() {
            return false;
        }
        self.automata_groups.borrow().iter().any(|g| groups.contains(g))
    }
    /// Updates the city situation fields.
    fn update_situation_fields(&self) {
        CitySituationAdvice::update_situation_fields(self);
    }
}

#[cfg(test)]
mod tests_fields;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of a situation advice can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<CitySituationAdviceState>();
    }

    /// Behaviour: a new advice starts with success condition 1 and success distance 16. Why: these are the constructor defaults before a script table is read.
    #[test]
    fn new_advice_has_constructor_defaults() {
        let a = CitySituationAdvice::new();
        assert_eq!(a.success_condition(), 1);
        assert_eq!(a.success_distance(), 16.0);
        assert_eq!(a.time_limit(), 0.0);
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let a = CitySituationAdvice::new();
        a.put_time_limit(2.5);
        a.put_time_limit(a.time_limit() * 2.0);
        assert_eq!(a.time_limit(), 5.0);
        a.put_situation_flags(0b101);
        assert_eq!(a.situation_flags(), 0b101);
        a.put_coverage_cells_max(9);
        assert_eq!(a.coverage_cells_max(), 9);
    }
}
