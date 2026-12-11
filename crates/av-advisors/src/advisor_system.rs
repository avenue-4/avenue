//! cTablePropertyReader, nsLua5: port of the original game module (sheet R3-O0-02).

use av_iface::msg::{self, MessageId};
use std::rc::Rc;

use av_iface::*;

/// Truncates to i64 as the x86 `cvttsd2si` instruction does, then keeps the low 32 bits. NaN and out-of-range values yield 0x8000000000000000, whose low half is 0 (unlike Rust's `as`, which saturates).
pub fn cvttsd2si_low32(v: f64) -> i32 {
    if v.is_nan() || v >= 9.223_372_036_854_776e18 || v < -9.223_372_036_854_776e18 {
        return 0;
    }
    (v.trunc_sat::<i64>()).trunc::<i32>()
}

/// Lua type tags that `has_field` accepts: `LUA_TNUMBER` and `LUA_TSTRING`.
pub const LUA_TNUMBER: i32 = 3;
pub const LUA_TSTRING: i32 = 4;

/// Reads the fields of a global Lua table, or of one entry of it.
pub struct TablePropertyReader {
    /// Stack top when the saver was constructed.
    pub saved_top: i32,
    /// Entry index (0 meaning the table itself).
    pub entry_index: i32,
    pub lua: Rc<dyn LuaInterface>,
    /// Whether the reader is valid.
    pub valid: bool,
    /// The result of the last string lookup.
    pub string_result: EngineString,
}

impl TablePropertyReader {
    /// Saves the current stack top and fetches the named global. It is valid when `index` lies in 0..=the global's length. A nonzero valid index then looks up that entry and is valid only if the entry is a table.
    pub fn new(lua: Rc<dyn LuaInterface>, name: &str, index: i32) -> Self {
        let top = lua.get_top();
        let mut r = Self { saved_top: top, entry_index: index, lua, valid: false, string_result: EngineString::new() };
        r.lua.get_global(name);
        let n = r.lua.get_n(-1);
        let valid = r.entry_index <= n && r.entry_index >= 0;
        r.valid = valid;
        if index == 0 || !valid {
            return r;
        }
        r.lua.push_number(f64::from(index));
        r.lua.get_table(-2);
        r.valid = r.lua.is_table(-1);
        r
    }

    /// If the reader is invalid, returns the existing string unchanged. Otherwise looks up `key` in the table, stores the value as a string, and pops the lookup result.
    pub fn get_string(&mut self, key: &str) -> &EngineString {
        if !self.valid {
            return &self.string_result;
        }
        self.string_result = EngineString::new();
        self.lua.push_string(key);
        self.lua.get_table(-2);
        let s = self.lua.to_string(-1);
        self.string_result = EngineString::from_str(s.as_deref().unwrap_or(""));
        self.lua.pop(1);
        &self.string_result
    }

    /// If the reader is invalid, returns 0. Otherwise looks up `key`, converts the value to a number, and truncates it to the low 32 bits of a 64-bit conversion, then pops the value.
    pub fn get_number_str(&self, key: &str) -> i32 {
        if !self.valid {
            return 0;
        }
        self.lua.push_string(key);
        self.lua.get_table(-2);
        let v = cvttsd2si_low32(self.lua.to_number(-1));
        self.lua.pop(1);
        v
    }

    /// As `get_number_str`, but the entry is looked up by numeric index.
    pub fn get_number(&self, index: i32) -> i32 {
        if !self.valid {
            return 0;
        }
        self.lua.push_number(f64::from(index));
        self.lua.get_table(-2);
        let v = cvttsd2si_low32(self.lua.to_number(-1));
        self.lua.pop(1);
        v
    }

    /// If the reader is invalid, returns false. Otherwise looks up `key` and reports whether the value is a number or a string, then pops the value.
    pub fn has_field(&self, key: &str) -> bool {
        if !self.valid {
            return false;
        }
        self.lua.push_string(key);
        self.lua.get_table(-2);
        let mut r = true;
        if self.lua.type_(-1) != LUA_TNUMBER {
            r = self.lua.type_(-1) == LUA_TSTRING;
        }
        self.lua.pop(1);
        r
    }
}

/// Restores the saved stack top, but only when the reader is valid. An invalid reader leaves the stack untouched.
impl Drop for TablePropertyReader {
    fn drop(&mut self) {
        if self.valid {
            self.lua.set_top(self.saved_top);
        }
    }
}

/// The two thread operations the stack position saver uses: reading the top (`get_top`) and setting
/// it (`set_top`). Unlike the original game, the saver does not add a reference to the thread in
/// its constructor or release it in its destructor; here the saver borrows the thread for its
/// lifetime.
pub trait Lua5ThreadTop {
    fn get_top(&self) -> i32;
    fn set_top(&self, i: i32);
}

impl Lua5ThreadTop for script::lua::Thread {
    fn get_top(&self) -> i32 {
        script::lua::Thread::get_top(self)
    }
    fn set_top(&self, i: i32) {
        script::lua::Thread::set_top(self, i);
    }
}

/// `nsLua5::cStackPosSaver`: restores a thread's stack top when it goes out of scope.
pub struct StackPosSaver<'a> {
    /// Saved top (0 without a thread).
    pub saved_top: i32,
    pub thread: Option<&'a dyn Lua5ThreadTop>,
}

impl<'a> StackPosSaver<'a> {
    /// Keeps the thread and its current stack top (0 when there is no thread).
    pub fn new(thread: Option<&'a dyn Lua5ThreadTop>) -> Self {
        let top = match thread {
            None => 0,
            Some(t) => t.get_top(),
        };
        Self { saved_top: top, thread }
    }
}

/// Restores the saved stack top when there is a thread.
impl Drop for StackPosSaver<'_> {
    fn drop(&mut self) {
        if let Some(t) = self.thread {
            t.set_top(self.saved_top);
        }
    }
}

// =============================================================================================
// AdvisorSystem (sheet R-O1-02a; the other slots are R-O1-02b's and stay `todo!` here). Layout:
// popup priority thresholds, loading flag, initialized flag, random generator, advisor map,
// scripting context, advisor window proc, string detokenizer, subscriber map, context advice list,
// data tags, and timer.
// =============================================================================================

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ops::Bound;
use std::rc::Weak;

use ::av_lib::lua_help::LuaHelp;
use av_api::msg::{MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use framework::libcxx::UnorderedMap;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};
use framework::random::Random;

use crate::advisor_ui_advisor_win_proc::AdvisorUIAdvisorWinProc;
use crate::advisor_ui_image_win_proc::LLAMA_CHEAT_ACTIVE;
use crate::advisors_helper::*;
use av_win::controls::grid::script::ato_uint32_hex_a;
use std::sync::atomic::Ordering;

/// Class identifier of the advisor system.
pub const CLSID_ADVISOR_SYSTEM: u32 = 0x4a0d_d616;
/// Additional interface ID that interface lookup accepts, besides the advisor system and base unknown interfaces.
pub const IID_IGZ_MESSAGE_TARGET_2_ADVISOR_SYSTEM: u32 = 0x4522_94aa;
pub const IID_IGZ_MESSAGE_TARGET_ADVISOR_SYSTEM: u32 = 0xe98b_2f57;
/// Name of the Lua table that holds the advisor definitions.
pub const K_ADVISOR_TABLE_NAME: &str = "advisors";
/// Format for advisor links: the `sc4://advice/` prefix followed by two 32-bit hex fields.
pub const K_ADVISOR_LINK_PREFIX_FORMAT: &str = "sc4://advice/%08x%08x";
/// Cheat-code head string for the llama-head cheat.
pub const K_CHEAT_CODE_ADVISOR_SYSTEM_LLAMA_HEAD_STRING: &str = "DollyLlama";
/// Cheat-code word for the advisor cheat.
pub const K_CHEAT_CODE_ADVISOR_STRING: &str = "Adv";
/// Cheat id registered at init and removed at shutdown.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const K_CHEAT_LLAMA_HEAD: u32 = -1430784982i32 as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const K_CHEAT_ADVISOR: u32 = -1457925538i32 as u32;
/// Message sent when all advisors are killed.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const K_MSG_ADVISORS_KILLED: u32 = -1979057557i32 as u32;
/// Message posted through the notify service when an advisor is loaded.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const K_MSG_ADVISOR_LOADED: u32 = -1979057558i32 as u32;
/// Message types subscribed to at init. The last one is the message that `tick_self` handles.
pub const K_MSG_ADVISOR_SYSTEM_A: u32 = <msg::CityPostInit as MessageId>::ID;
pub const K_MSG_ADVISOR_SYSTEM_B: u32 = <msg::AdvisorSystemB as MessageId>::ID;
pub const K_MSG_ADVISOR_TICK: u32 = <msg::AdvisorTick as MessageId>::ID;
/// Subscriptions added at init and removed at shutdown, in this order.
pub const ADVISOR_SYSTEM_SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::CityPostInit, msg::AdvisorSystemB, msg::AdvisorTick];
/// Message posted when an advisor is removed.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const K_MSG_ADVISOR_REMOVED: u32 = -1979057559i32 as u32;
/// Cheat-code message that the message handler dispatches on.
pub const K_MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
/// Messages posted by the advisor cheat: -guids, -trigger, -print, -refresh.
pub const K_MSG_ADVISOR_GUIDS: u32 = <msg::AdvisorGuids as MessageId>::ID;
pub const K_MSG_ADVISOR_TRIGGER: u32 = <msg::AdvisorTrigger as MessageId>::ID;
pub const K_MSG_ADVISOR_PRINT: u32 = <msg::AdvisorPrint as MessageId>::ID;
pub const K_MSG_ADVISOR_REFRESH: u32 = <msg::AdvisorRefresh as MessageId>::ID;
/// Event pushed on `K_MSG_ADVISOR_SYSTEM_B`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const K_EVENT_ADVISOR_SYSTEM_B: i32 = 0xaa31_a210u32 as i32;
/// Resource group that holds the advisor scripts.
pub const K_ADVISOR_SCRIPT_GROUP: u32 = 0x4a5e_8ef6;
/// Lua 5.0 type tags compared by the original (`LUA_TFUNCTION` 6, `LUA_TUSERDATA` 7).
pub const LUA_TFUNCTION: i32 = 6;
pub const LUA_TUSERDATA: i32 = 7;

thread_local! {
    /// Held weakly, so this handle does not keep the singleton alive.
    static INSTANCE: RefCell<Option<Weak<AdvisorSystem>>> = const { RefCell::new(None) };
}

/// The live singleton instance, if any.
pub fn instance() -> Option<Rc<AdvisorSystem>> {
    INSTANCE.with(|s| s.borrow().as_ref().and_then(std::rc::Weak::upgrade))
}

/// `SL::spMS2` as the message server (same helper as av-automata/src/automata.rs).
fn ms2() -> Rc<dyn MessageServer2Interface> {
    av_iface::prelude::ctx().ms2()
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttsd2si64 as cvttsd2si_64;

/// Advisors subscribed to an event ID, keyed by address.
/// One subscription: the advisor's address (identity only, never dereferenced) and a weak handle.
type Subscription = (usize, Weak<dyn AdvisorInterface>);
/// Event id -> subscriptions ordered by a monotonic registration sequence (creation order), so event
/// delivery never depends on where the allocator happened to place an advisor.
type EventSubscribers = BTreeMap<i32, BTreeMap<u64, Subscription>>;

/// AdvisorSystem.
pub struct AdvisorSystem {
    me: Weak<AdvisorSystem>,
    /// Plain scalar state, kept in one `Send + Sync` struct behind a single borrow cell.
    st: RefCell<AdvisorSystemState>,
    /// Whether Init has finished.
    pub initialized: Cell<bool>,
    /// Random source, seeded from the current time XOR the clock.
    pub random: RefCell<Random>,
    /// A map from advisor id to advisor.
    pub advisors: RefCell<BTreeMap<i32, Rc<dyn AdvisorInterface>>>,
    /// Ids whose advisor read back as null. Such entries still count toward the advisor map's size (checked on save and during init), but the non-null map cannot hold them, so they are tracked here. Disjoint from `advisors`.
    pub null_advisor_ids: RefCell<std::collections::BTreeSet<i32>>,
    /// The Lua scripting context (added a reference when stored).
    pub scripting_context: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// The advisor window proc (created by startAdvisorWindow, R-O1-02b).
    pub advisor_win_proc: RefCell<Option<Rc<AdvisorUIAdvisorWinProc>>>,
    /// The string detokenizer (added a reference when stored).
    pub string_detokenizer: RefCell<Option<Rc<dyn StringDetokenizerInterface>>>,
    /// A map from event id to the advisors subscribed to it, in subscription order. No reference is
    /// added: the entries hold weak handles.
    pub event_subscribers: RefCell<EventSubscribers>,
    /// The context advice stack.
    pub context_advice: RefCell<Vec<Option<Rc<dyn AdviceInterface>>>>,
    /// The Lua tags made by Init (`GetDataTag` reads them).
    pub data_tags: RefCell<Vec<i32>>,
    /// Timer started at construction, measuring in milliseconds.
    pub timer: av_win::controls::value_support::Timer,
}

/// Plain-data members of [`AdvisorSystem`].
#[derive(Clone, Debug)]
pub(crate) struct AdvisorSystemState {
    /// Popup priority thresholds [low, medium, high]. The constructor leaves them
    /// uninitialized (0 here); `init_advice_popup_priority_thresholds` fills them.
    pub(crate) popup_priority_thresholds: [i32; 3],
    /// Set by Read and `DoMessage` while a city is being loaded: Init skips `load_advisors`.
    pub(crate) loading_city: bool,
    pub(crate) last_day_number: i32,
    pub(crate) reload_pending: bool,
    /// The next subscription sequence number handed out by `subscribe_to_event`.
    pub(crate) next_subscription_seq: u64,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AdvisorSystemState>();
};

plain_state_accessors!(AdvisorSystem, st, {
    /// Popup priority thresholds [low, medium, high]. The constructor leaves them
    /// uninitialized (0 here); `init_advice_popup_priority_thresholds` fills them.
    popup_priority_thresholds / put_popup_priority_thresholds: [i32; 3],
    /// Set by Read and `DoMessage` while a city is being loaded: Init skips `load_advisors`.
    loading_city / put_loading_city: bool,
    last_day_number / put_last_day_number: i32,
    reload_pending / put_reload_pending: bool,
    /// The next subscription sequence number handed out by `subscribe_to_event`.
    next_subscription_seq / put_next_subscription_seq: u64,
});

impl AdvisorSystem {
    /// Constructs the system: flags cleared, random source seeded, empty maps and vectors, null pointers, the timer started (see `timer`), and the singleton pointer set to this instance.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(AdvisorSystemState {
                popup_priority_thresholds: [0; 3],
                loading_city: false,
                last_day_number: 0,
                reload_pending: false,
                next_subscription_seq: 0,
            }),
            initialized: Cell::new(false),
            random: RefCell::new(Random::new(u32::MAX)),
            advisors: RefCell::new(BTreeMap::new()),
            null_advisor_ids: RefCell::new(std::collections::BTreeSet::new()),
            scripting_context: RefCell::new(None),
            advisor_win_proc: RefCell::new(None),
            string_detokenizer: RefCell::new(None),
            event_subscribers: RefCell::new(BTreeMap::new()),
            context_advice: RefCell::new(Vec::new()),
            data_tags: RefCell::new(Vec::new()),
            timer: {
                let t = av_win::controls::value_support::Timer::new(4);
                t.start();
                t
            },
        });
        INSTANCE.with(|s| *s.borrow_mut() = Some(Rc::downgrade(&rc)));
        THREAD_STATE.with(|tls| tls.advisor_systems.publish(&rc));
        rc
    }

    fn ctx(&self) -> Rc<dyn LuaInterface> {
        self.scripting_context.borrow().clone().expect("scriptingContext null (the original crashes)")
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4AdvisorSystem alive") as TargetRef
    }

    /// Sends the kill-advisors message with no data. Then, while advisors remain, removes the first one by its id and shuts it down. Finally clears the event map.
    pub fn kill_advisors(&self) {
        ms2().send(&msg::AdvisorsKilled {});
        loop {
            let first = match self.advisors.borrow().values().next() {
                Some(a) => a.clone(),
                None => break,
            };
            let id = first.get_id();
            AdvisorSystemInterface::remove_advisor(self, id);
            first.shutdown();
        }
        self.event_subscribers.borrow_mut().clear();
    }

    /// Pushes each Lua extension entry into its target table. Non-global entries go in the `game` table when `global` is false; global entries go in the globals table when `global` is true. If the stack top moved, registers the function under a temporary name and assigns it to the entry's name in that table. Restores the stack top at the end.
    pub fn register_api(&self, global: bool) -> bool {
        let ctx = self.ctx();
        let top = ctx.get_top();
        crate::advice_api::with_g_lua_extensions(|v| {
            for (i, e) in v.iter().enumerate() {
                if !e.global && !global {
                    ctx.get_global("game");
                } else if e.global && global {
                    ctx.get_globals();
                }
                if ctx.get_top() != top {
                    ctx.register(lua_extension_trampoline(i), "_tf_");
                    ctx.push_string(e.name);
                    ctx.get_global("_tf_");
                    ctx.set_table(-3);
                    ctx.pop(1);
                }
            }
        });
        ctx.set_top(top);
        true
    }

    /// Zeroes an internal field, then calls `_on_reload` if it is a function (otherwise the value is left on the stack). Loads the advisor scripts from the data and plugin `advisors/` directories in the advisor script group, loads package scripts, registers the API into `game`, and sets the tutorial registry's Lua state.
    pub fn reload_data(&self) -> bool {
        self.put_reload_pending(false);
        let ctx = self.ctx();
        ctx.get_global("_on_reload");
        if ctx.type_(-1) == LUA_TFUNCTION {
            ctx.call_protected(0, 0);
        }
        let app = av_iface::prelude::ctx().sc4();
        let mut data_dir = EngineString::new();
        app.get_data_directory(&mut data_dir, -1);
        data_dir.append("advisors/");
        let mut plugin_dir = EngineString::new();
        app.get_plugin_directory(&mut plugin_dir);
        plugin_dir.append("advisors/");
        LuaHelp::update_resources_from_directory(K_ADVISOR_SCRIPT_GROUP, data_dir.to_char());
        LuaHelp::update_resources_from_directory(K_ADVISOR_SCRIPT_GROUP, plugin_dir.to_char());
        LuaHelp::load_package_scripts(&*ctx, K_ADVISOR_SCRIPT_GROUP, 0);
        self.register_api(false);
        let reg = app.get_tutorial_registry();
        tutorial_registry_set_lua(&reg, Some(ctx));
        true
    }

    /// Loads the advisor at `index` from the advisors table. When its id is nonzero, fetches its class object by class id, stores it in the advisor map under that id, and initializes it with `index`. If init fails, removes the advisor by id; if it succeeds, posts the loaded message with the advisor. Always returns false.
    pub fn load_advisor(&self, index: i32) -> bool {
        let r = TablePropertyReader::new(self.ctx(), K_ADVISOR_TABLE_NAME, index);
        if r.valid {
            let class_id = r.get_number_str("class_id");
            let id = r.get_number_str("id");
            if id != 0
                && let Some(adv) = gzcom_get_class_object_advisor(class_id.cast_unsigned())
            {
                // Inserts the advisor, replacing any previous entry for that id. Reference counts are maintained for real (AddRef the new, Release the old), since they are observable.
                let old = self.advisors.borrow_mut().insert(id, adv.clone());
                let same = old.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&adv)));
                if !same {
                    framework::refcount::add_ref(&*adv); // Adds a reference to the advisor.
                    if let Some(o) = &old {
                        framework::refcount::release(&**o); // Releases the reference.
                    }
                }
                drop(old);
                if adv.init(index) {
                    s_notify_advisor(true, &msg::AdvisorLoaded { advisor: Some(adv.clone()) });
                } else {
                    AdvisorSystemInterface::remove_advisor(self, id);
                }
                // l56's Release (the GetClassObject reference).
                framework::refcount::release(&*adv); // Releases the advisor reference obtained during loading.
            }
        }
        false
    }

    /// Loads the advisors listed in the advisors table. When the table is valid, it reads the table's length, pops it from the Lua stack, and calls [`load_advisor`] for indices 1 through that length.
    pub fn load_advisors(&self) -> bool {
        let ctx = self.ctx();
        let valid = TablePropertyReader::new(ctx.clone(), K_ADVISOR_TABLE_NAME, 0).valid;
        if !valid {
            return false;
        }
        ctx.get_global(K_ADVISOR_TABLE_NAME);
        let n = ctx.get_n(-1);
        ctx.pop(1);
        let mut i = 0;
        while i < n {
            i += 1;
            self.load_advisor(i);
        }
        true
    }

    /// For each entry with a nonzero "id", looks up the advisor with that id. If none exists, loads it with [`load_advisor`]; if it exists, re-initializes it with its index. The entry's reader stays alive across the call.
    pub fn update_advisors(&self) -> bool {
        let ctx = self.ctx();
        let valid = TablePropertyReader::new(ctx.clone(), K_ADVISOR_TABLE_NAME, 0).valid;
        if !valid {
            return false;
        }
        ctx.get_global(K_ADVISOR_TABLE_NAME);
        let n = ctx.get_n(-1);
        ctx.pop(1);
        if n <= 0 {
            return true;
        }
        let mut i = 0;
        loop {
            i += 1;
            let r = TablePropertyReader::new(ctx.clone(), K_ADVISOR_TABLE_NAME, i);
            if r.valid {
                let id = r.get_number_str("id");
                if id != 0 {
                    match AdvisorSystemInterface::get_advisor(self, id) {
                        None => {
                            self.load_advisor(i);
                        }
                        Some(a) => {
                            a.init(i);
                        }
                    }
                }
            }
            drop(r);
            if i >= n {
                break;
            }
        }
        true
    }

    /// Sets all three advice popup priority thresholds to 100. Then reads `tuning_constants.ADVICE_POPUP_PRIORITIES_BY_SKILL_LEVEL` as a map and sets the thresholds for "low", "medium" and "high" from indices 0, 1 and 2. The Lua stack top is saved through the scripting context's own top, which is the same Lua stack.
    pub fn init_advice_popup_priority_thresholds(&self) {
        self.put_popup_priority_thresholds([100; 3]);
        let Some(ctx) = self.scripting_context.borrow().clone() else {
            return;
        };
        let saved = ctx.get_top();
        ctx.get_global("tuning_constants");
        if ctx.is_table(-1) {
            ctx.push_string("ADVICE_POPUP_PRIORITIES_BY_SKILL_LEVEL");
            ctx.get_table(-2);
            if ctx.is_table(-1) {
                let mut m: UnorderedMap<String, i32> = UnorderedMap::new();
                if LuaHelp::read_table_as_map(&*ctx, &mut m, -1) {
                    for (k, v) in &m {
                        let slot = match k.as_str() {
                            "low" => Some(0),
                            "medium" => Some(1),
                            "high" => Some(2),
                            _ => None,
                        };
                        if let Some(s) = slot {
                            let mut t = self.popup_priority_thresholds();
                            t[s] = *v;
                            self.put_popup_priority_thresholds(t);
                        }
                    }
                }
            }
        }
        ctx.set_top(saved);
    }

    pub fn init_impl(&self) -> bool {
        if !self.initialized.get() {
            let lua = av_iface::prelude::ctx().try_lua();
            *self.scripting_context.borrow_mut() = lua.clone();
            let ctx = lua.expect("SL::spLua null (the original crashes)");
            ctx.open(126);
            self.register_api(true);
            for _ in 0..2 {
                let tag = ctx.new_tag();
                self.data_tags.borrow_mut().push(tag);
                ctx.push_c_closure(gc_tag_method, 0);
                ctx.set_tag_method(tag, "gc");
            }
            let det = av_iface::prelude::ctx().try_string_detokenizer();
            *self.string_detokenizer.borrow_mut() = det.clone();
            det.expect("SL::spStringDetokenizer null (the original crashes)").add_unknown_token_replacement_method(
                g_advice_detokenizer_function,
                std::ptr::from_ref::<Self>(self) as *mut c_void,
                true,
            );
            self.reload_data();
            if (!self.advisors.borrow().is_empty() || !self.null_advisor_ids.borrow().is_empty())
                && !self.loading_city()
            {
                self.kill_advisors();
            }
            if av_iface::prelude::ctx().try_ccm().is_some() {
                ccm_add_notification2(self, 0);
                ccm_register_cheat_code(K_CHEAT_LLAMA_HEAD, K_CHEAT_CODE_ADVISOR_SYSTEM_LLAMA_HEAD_STRING);
                let app = av_iface::prelude::ctx().sc4();
                if app.get_debug_functionality_enabled() {
                    ccm_register_cheat_code(K_CHEAT_ADVISOR, K_CHEAT_CODE_ADVISOR_STRING);
                }
            }
            if !self.loading_city() {
                self.load_advisors();
            }
            self.initialized.set(true);
            self.update_advisors();
            self.init_advice_popup_priority_thresholds();
            ADVISOR_SYSTEM_SUBSCRIPTIONS.add(&*ms2(), &self.target());
        }
        let old = self.advisor_win_proc.borrow_mut().take();
        drop(old);
        self.start_advisor_window();
        true
    }

    /// Known quirk kept deliberately: the detokenizer method is removed along with the scripting context it is stored in, though initialization registers it using `this`.
    pub fn shutdown_impl(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        let ctx = self.scripting_context.borrow().clone();
        let data = ctx.as_ref().map_or(std::ptr::null_mut(), |c| Rc::as_ptr(c).cast::<()>() as *mut c_void);
        let det = self.string_detokenizer.borrow().clone();
        det.expect("string detokenizer null (the original crashes)").add_unknown_token_replacement_method(
            g_advice_detokenizer_function,
            data,
            false,
        );
        let old = self.string_detokenizer.borrow_mut().take();
        drop(old);
        ADVISOR_SYSTEM_SUBSCRIPTIONS.remove(&*ms2(), &self.target());
        if self.advisor_win_proc.borrow().is_some() {
            self.remove_win_procs();
            let old = self.advisor_win_proc.borrow_mut().take();
            drop(old);
        }
        self.kill_advisors();
        let app = av_iface::prelude::ctx().sc4();
        if av_iface::prelude::ctx().try_ccm().is_some() {
            ccm_remove_notification2(self, 0);
            ccm_unregister_cheat_code(K_CHEAT_LLAMA_HEAD);
            if app.get_debug_functionality_enabled() {
                ccm_unregister_cheat_code(K_CHEAT_ADVISOR);
            }
        }
        let ctx = ctx.expect("scriptingContext null (the original crashes)");
        ctx.push_string("game");
        ctx.push_nil();
        ctx.raw_set(-10001);
        ctx.set_gc_threshold(0);
        ctx.close();
        let old = self.scripting_context.borrow_mut().take();
        drop(old);
        tutorial_registry_set_lua(&app.get_tutorial_registry(), None);
        self.initialized.set(false);
        true
    }

    /// Simulates every advisor with `arg`, visiting them in key order.
    pub fn simulate_all_advisors(&self, tick: i32) {
        let mut cur: Option<i32> = None;
        loop {
            let next = {
                let m = self.advisors.borrow();
                let e = match cur {
                    None => m.iter().next(),
                    Some(k) => m.range((Bound::Excluded(k), Bound::Unbounded)).next(),
                };
                e.map(|(k, v)| (*k, v.clone()))
            };
            let Some((k, adv)) = next else { break };
            adv.simulate(tick);
            cur = Some(k);
        }
    }

    /// Posts the tick message to the message queue without sending it immediately.
    pub fn tick_self(&self) {
        ms2().post(&msg::AdvisorTick {}, false);
    }

    /// If there is no advisor window proc, creates one, keeps a reference to it, and initializes it.
    pub fn start_advisor_window(&self) {
        if self.advisor_win_proc.borrow().is_some() {
            return;
        }
        let wp = AdvisorUIAdvisorWinProc::new();
        *self.advisor_win_proc.borrow_mut() = Some(wp.clone());
        wp.init();
    }

    /// Shuts down the advisor window proc, then clears its slot and releases it.
    pub fn remove_win_procs(&self) {
        let Some(wp) = self.advisor_win_proc.borrow().clone() else { return };
        wp.shutdown();
        let old = self.advisor_win_proc.borrow_mut().take();
        drop(old);
    }

    /// Returns the current advisor window proc, if any.
    pub fn get_advisor_win_proc(&self) -> Option<Rc<AdvisorUIAdvisorWinProc>> {
        self.advisor_win_proc.borrow().clone()
    }

    /// Returns false when there is no advisor window proc; otherwise returns whether that window is visible.
    pub fn is_advisor_window_visible(&self) -> bool {
        let wp = self.advisor_win_proc.borrow().clone();
        match wp {
            None => false,
            Some(wp) => wp.is_visible(),
        }
    }

    /// Shows the advisor window, if there is one.
    pub fn show_advisor_window(&self) {
        let wp = self.advisor_win_proc.borrow().clone();
        if let Some(wp) = wp {
            wp.show_window();
        }
    }

    /// Hides the advisor window, if there is one.
    pub fn hide_advisor_window(&self) {
        let wp = self.advisor_win_proc.borrow().clone();
        if let Some(wp) = wp {
            wp.hide_window();
        }
    }

    /// The advisor system behind an advisor-system interface handle, read from this crate's typed
    /// slot: how callers reach the methods the interface does not carry. None for a system this
    /// crate did not create (a test double).
    pub fn concrete(a: &Rc<dyn AdvisorSystemInterface>) -> Option<Rc<AdvisorSystem>> {
        THREAD_STATE.with(|tls| tls.advisor_systems.get(a))
    }

    /// Always returns true.
    pub fn do_message_gz(&self, _msg: &av_win::Message) -> bool {
        true
    }

    /// Returns the elapsed time in milliseconds, truncated to 32 bits. The injected timer reports the same count.
    fn timer_elapsed(&self) -> u32 {
        self.timer.get_elapsed_time()
    }

    /// Restarts the timer from the current SDL tick count and clears the second field to zero.
    fn timer_restart(&self) {
        self.timer.restart();
    }

    /// Always returns true. Dispatches on message type:
    /// - cheat (0x230e27ac): Data1 0xaab7f42a toggles mbLlamaCheatActive. Message 0xa919d25e parses the cheat text from its second payload as a [`CheatCmdLine`]: `-guids:on|off` posts 0xea917750 with Data1 1 or 0 (exact, case-sensitive compare); otherwise `-trigger:X` posts 0x4a91dd6e and `-print:X` posts 0x4a92ecef, both with Data1 `AtoUint32HexA(X)`; otherwise `-refresh` posts 0x8a917759; otherwise `-reload` runs `reload_data` and `update_advisors`.
    /// - 0x26d31ec4: posts PushEvent(0xaa31a210, null), calls `tick_self`, and calls `simulate_all_advisors(1)` while the last-day field is <= 0.
    /// - 0xca5501f2 (tick): does nothing while the city exists and is not established. A new simulation day (`DayNumber`, signed, greater than the stored last-day field) is stored. On day 28 the Lua GC runs (count and threshold read, threshold set to 0) and `simulate_all_advisors(1)` is called. Then the globals `g_year`, `g_month`, `g_day`, `g_date` and `g_year_count` are set through `SetGlobalValue`; the year count is the year minus the simulation start year, as a wrapping unsigned 32-bit difference. The common tail then runs. On the same day, the tail runs only when the simulator is paused and the timer has at least 501 ms. The tail sets the flag field, calls `reload_data` and `update_advisors`, calls `simulate_all_advisors(0)`, and restarts the timer. `tick_self` is always called.
    /// - 0x26d31ec1 (city init): when the city reports it is established, calls `tick_self` and, while the last-day field is <= 0, `simulate_all_advisors(1)`; clears the second flag field.
    pub fn do_message2(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::Cheat(m) => {
                let id = m.cheat_id;
                if id == K_CHEAT_LLAMA_HEAD {
                    LLAMA_CHEAT_ACTIVE.fetch_xor(true, Ordering::Relaxed);
                    return true;
                }
                if id != K_CHEAT_ADVISOR {
                    return true;
                }
                let text = msg.get_string().expect("GetVoid2 null (the original crashes)");
                let cmd = CheatCmdLine::new(&text);
                let mut value = String::new();
                if cmd.is_switch_present_value("guids", &mut value, true) {
                    let on = match value.as_str() {
                        "on" => Some(1u64),
                        "off" => Some(0u64),
                        _ => None,
                    };
                    if let Some(d) = on {
                        post_msg(&msg::AdvisorGuids { on: d.trunc::<u32>() });
                    }
                } else if cmd.is_switch_present_value("trigger", &mut value, true) {
                    let v = ato_uint32_hex_a(value.as_bytes());
                    post_msg(&msg::AdvisorTrigger { value: v });
                } else if cmd.is_switch_present_value("print", &mut value, true) {
                    let v = ato_uint32_hex_a(value.as_bytes());
                    post_msg(&msg::AdvisorPrint { value: v });
                } else if cmd.is_switch_present("refresh") {
                    post_msg(&msg::AdvisorRefresh {});
                } else if cmd.is_switch_present("reload") {
                    self.reload_data();
                    self.update_advisors();
                }
                true
            }
            msg::AdvisorSystemB(_) => {
                AdvisorSystemInterface::push_event(self, K_EVENT_ADVISOR_SYSTEM_B, None);
                self.tick_self();
                if self.last_day_number() <= 0 {
                    self.simulate_all_advisors(1);
                }
                true
            }
            msg::AdvisorTick(_) => {
                if let Some(city) = av_iface::prelude::ctx().try_city()
                    && !city.get_established() {
                        return true;
                    }
                let sim = av_iface::prelude::ctx().simulator();
                let jday = sim.get_sim_date().expect("GetSimDate null (the original crashes)").day_number();
                let date = framework::date::JulianDate::from_jday(jday);
                let tail = if jday.cast_signed() > self.last_day_number() {
                    self.put_last_day_number(jday.cast_signed());
                    if date.day_of_month() == 28 {
                        let ctx = self.ctx();
                        ctx.get_gc_count();
                        ctx.get_gc_threshold();
                        ctx.set_gc_threshold(0);
                        self.simulate_all_advisors(1);
                    }
                    AdvisorSystemInterface::set_global_value(self, "g_year", f64::from(date.year()));
                    AdvisorSystemInterface::set_global_value(self, "g_month", f64::from(date.month()));
                    AdvisorSystemInterface::set_global_value(self, "g_day", f64::from(date.day_of_month()));
                    AdvisorSystemInterface::set_global_value(self, "g_date", f64::from(jday));
                    let start = SharedDate::default();
                    sim.get_sim_start_date(&start);
                    let start_year = DateInterface::year(&start);
                    // Computed as a wrapping 32-bit subtraction, zero-extended, and converted to a float.
                    let count = date.year().wrapping_sub(start_year);
                    AdvisorSystemInterface::set_global_value(self, "g_year_count", f64::from(count));
                    true
                } else {
                    sim.is_any_paused() && self.timer_elapsed() >= 501
                };
                if tail {
                    if self.reload_pending() {
                        self.reload_data();
                        self.update_advisors();
                    }
                    self.simulate_all_advisors(0);
                    self.timer_restart();
                }
                self.tick_self();
                true
            }
            msg::CityPostInit(m) => {
                let city = m.city.expect("GetVoid1 null (the original crashes)");
                if city.get_established() {
                    self.tick_self();
                    if self.last_day_number() <= 0 {
                        self.simulate_all_advisors(1);
                    }
                }
                self.put_loading_city(false);
                true
            }
            _ => true,
        })
    }

    /// Subjects and strings are pushed to Lua as userdata. A strong reference is boxed for the value, and the "gc" tag method releases it using the userdata tag (tag 0 for a subject, tag 1 for a string).
    fn user_data_subject(s: &Rc<dyn AdviceSubjectInterface>) -> *mut c_void {
        Box::into_raw(Box::new(s.clone())).cast::<c_void>()
    }
}

/// Posts a new standard message copied from the cheat message, without sending it immediately.
fn post_msg<M: MessageId<Data = M>>(m: &M) {
    ms2().post(m, false);
}

/// Command-line parser behind the cheat handling: [`framework::cmdline::CmdLine`].
struct CheatCmdLine(framework::cmdline::CmdLine);

impl CheatCmdLine {
    /// Builds the command line from the given text.
    fn new(s: &str) -> Self {
        CheatCmdLine(framework::cmdline::CmdLine::from_command_line(s))
    }
    framework::delegate! { to self.0;
        /// Returns whether the switch `key` is present, storing its value in `value`. `strip_quotes` controls whether quotes around the value are removed.
        fn is_switch_present_value(&self, key: &str, value: &mut String, strip_quotes: bool) -> bool;
        /// Returns whether the switch `key` is present.
        fn is_switch_present(&self, key: &str) -> bool;
    }
}

/// Parses a hex value like C's `%08x`: leading whitespace is skipped without counting, then at most 8 characters of an optional sign, an optional 0x or 0X prefix, and hex digits. Returns None when no digit matched.
fn scan_hex8(s: &[u8], pos: &mut usize) -> Option<u32> {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = *pos;
    while matches!(at(i), b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let end = i + 8;
    let mut neg = false;
    if i < end && (at(i) == b'+' || at(i) == b'-') {
        neg = at(i) == b'-';
        i += 1;
    }
    let mut digits = 0;
    if i + 1 < end && at(i) == b'0' && (at(i + 1) | 0x20) == b'x' {
        i += 2;
        digits = 1; // the "0" alone already matched
    }
    let mut v: u32 = 0;
    while i < end {
        let Some(h) = (at(i) as char).to_digit(16) else { break };
        v = v.wrapping_mul(16).wrapping_add(h);
        digits += 1;
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    *pos = i;
    Some(if neg { v.wrapping_neg() } else { v })
}

/// Clears the singleton instance. The members' cleanup is handled by Rust's drop.
impl Drop for AdvisorSystem {
    fn drop(&mut self) {
        let _ = INSTANCE.try_with(|s| *s.borrow_mut() = None);
    }
}

/// Posts (when `post` is set) or sends a notification whose payload is the advisor. The message's unknown interface is the advisor's interface 1, or null without an advisor. That query never fails here, so the no-message case cannot occur.
/// Sent types are `AdvisorLoaded` (0x8a09fa6a) and `AdvisorRemoved` (0x8a09fa69).
pub fn s_notify_advisor<M: MessageId<Data = M>>(post: bool, m: &M) {
    let ms2 = ms2();
    if post {
        ms2.post(m, false);
    } else {
        ms2.send(m);
    }
}

/// The "gc" tag method. When the Lua state is the singleton's scripting context and the value at the top is a userdata tagged as a subject (0) or string (1), releases the boxed object held by the user tag. Always returns 0.
pub fn gc_tag_method_with(lua: Option<&Rc<dyn LuaInterface>>) -> i32 {
    if let (Some(inst), Some(l32)) = (instance(), lua)
        && let Some(scripting_ctx) = AdvisorSystemInterface::get_scripting_context(&*inst)
        && Rc::as_ptr(&scripting_ctx).cast::<()>() == Rc::as_ptr(l32).cast::<()>()
        && l32.type_(-1) == LUA_TUSERDATA
    {
        let tag = l32.tag(-1);
        if tag == AdvisorSystemInterface::get_data_tag(&*inst, 0) {
            release_user_tag(&**l32, -1, UserTagKind::Subject);
        } else if l32.tag(-1) == AdvisorSystemInterface::get_data_tag(&*inst, 1) {
            release_user_tag(&**l32, -1, UserTagKind::String);
        }
    }
    0
}

/// The `lua_CFunction` pushed as the "gc" tag method.
///
/// # Safety
/// `l` must be a live Lua state of this game (the one the "gc" tag method is called on).
pub unsafe extern "C" fn gc_tag_method(l: *mut av_iface::lua_State) -> LuaCInt {
    gc_tag_method_with(lua_state_sclua(l).as_ref())
}

/// The integer a Lua C function returns: the number of results it left on the stack.
type LuaCInt = std::ffi::c_int;

/// A Lua C function, written out with the exact signature the scripting interface takes, so the
/// functions below are passed to it as they are.
type LuaCFunction = unsafe extern "C" fn(*mut av_iface::lua_State) -> LuaCInt;

/// Queries the top value of the Lua state for the scripting interface and returns the av_lua implementation stored in the static-class slot (`ctx().sclua_of_state_statics()`). Returns None when the query fails.
fn lua_state_sclua(l: *mut av_iface::lua_State) -> Option<Rc<dyn LuaInterface>> {
    av_iface::sclua_of_state(l)
}

/// The scripting interface of `l` as a plain pointer: the reference the lookup returns is released
/// here, before the caller uses the pointer. A Lua C function that runs an extension then owns
/// nothing with a destructor while the extension may raise a Lua error: Lua 5.0 raises with
/// `longjmp`, which on Windows unwinds the stack and runs the cleanups of every frame it crosses
/// (freeing a value twice), and elsewhere skips them (leaking the reference). Never inlined, so the
/// reference lives and dies in a frame that has returned before the extension runs.
#[inline(never)]
fn lua_state_sclua_ptr(l: *mut av_iface::lua_State) -> Option<std::ptr::NonNull<dyn LuaInterface>> {
    lua_state_sclua(l).map(|lua| std::ptr::NonNull::from(&*lua))
}

/// Registers the Lua function for each extension index. Entries take the resolved scripting interface rather than querying it themselves; one C thunk per index performs that query ([`lua_state_sclua_ptr`]) and then calls the entry.
/// The thunk owns no value with a destructor, so an extension that raises a Lua error (`print`
/// when `tostring` fails) unwinds through it safely.
unsafe extern "C" fn lua_extension_thunk<const I: usize>(l: *mut av_iface::lua_State) -> LuaCInt {
    let f = crate::advice_api::with_g_lua_extensions(|v| v[I].function);
    let lua = lua_state_sclua_ptr(l).expect("L[-1]->InterfaceLookup(cISCLua) failed (the extension reads a null)");
    // SAFETY: the interface is the interpreter that owns the running Lua state; its owner (the
    // script server or the advisor system) keeps it alive while any of its scripts run.
    f(unsafe { lua.as_ref() })
}

macro_rules! lua_extension_thunks {
    ($($i:literal)*) => { [$(lua_extension_thunk::<$i> as LuaCFunction),*] };
}

/// One thunk per extension index (38 from the advice API and 9 from the advice UI today).
static LUA_EXTENSION_THUNKS: [LuaCFunction; 64] = lua_extension_thunks!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63);

/// The Lua C function for an extension index: that index's thunk, as `ISCLua::register` takes it.
fn lua_extension_trampoline(index: usize) -> LuaCFunction {
    *LUA_EXTENSION_THUNKS.get(index).expect("more gLUAExtensions entries than thunks")
}

/// What a data-tagged userdata of the advisor scripts holds (the crate's convention: tag 0 a
/// leaked `Box<Rc<dyn AdviceSubjectInterface>>`, tag 1 a leaked `Box<EngineString>`; `advice_api.rs`,
/// `my_sim.rs`, `SetGlobalValue`).
#[derive(Clone, Copy)]
enum UserTagKind {
    Subject,
    String,
}

/// Releases the object behind the user tag at `idx`, when it is not null. The tag is read as the pointer stored in the userdata, through `ToUserData` rather than `ISCLua::to_user_tag`, which returns only the low 32 bits. The release frees the box created when the value was pushed.
fn release_user_tag(lua: &dyn LuaInterface, idx: i32, kind: UserTagKind) {
    let ud = lua.to_user_data(idx);
    assert!(!ud.is_null(), "ToUserTag of a null userdata (the original crashes)");
    // SAFETY: a userdata with one of the advisor data tags holds the pointer of the box (8 B).
    let p = unsafe { *(ud as *const *mut c_void) };
    if p.is_null() {
        return;
    }
    // SAFETY: the box was leaked by the push of this tag (see UserTagKind).
    match kind {
        // SAFETY: as above, a leaked `Box<Rc<..>>` freed exactly once by the gc tag method.
        UserTagKind::Subject => drop(unsafe { Box::from_raw(p.cast::<Rc<dyn AdviceSubjectInterface>>()) }),
        // SAFETY: as above, a leaked `Box<EngineString>` freed exactly once by the gc tag method.
        UserTagKind::String => drop(unsafe { Box::from_raw(p.cast::<EngineString>()) }),
    }
}

/// Sets the registry's Lua interface. A null value, or the one already set, returns false with no other effect. Otherwise shuts the registry down, stores the new interface (holding a reference and releasing the old one), and returns the result of [`tutorial_registry_init`].
fn tutorial_registry_set_lua(reg: &AppTutorialRegistry, lua: Option<Rc<dyn LuaInterface>>) -> bool {
    let Some(a2) = lua else { return false };
    let same = reg.lua.borrow().as_ref().is_some_and(|c| std::ptr::addr_eq(Rc::as_ptr(c), Rc::as_ptr(&a2)));
    if same {
        return false;
    }
    tutorial_registry_shutdown(reg);
    let old = reg.lua.borrow_mut().replace(a2);
    drop(old);
    tutorial_registry_init(reg)
}

/// When no Lua interface is set yet, finds one: gets the Lua script server from the framework's service pointer (none gives None), takes its interpreter (none gives None), and queries the interpreter for the scripting interface (failure gives None).
fn tutorial_registry_lua_from_server(reg: &AppTutorialRegistry) -> Option<Rc<dyn LuaInterface>> {
    let server = av_iface::prelude::ctx().try_lua_script_server()?;
    let l = server.borrow().lua()?.state();
    let old = reg.lua.borrow_mut().take();
    drop(old);
    let s = av_iface::sclua_of_state(l.cast())?;
    reg.lua.replace(Some(s.clone()));
    Some(s)
}

/// Shuts the registry down: both maps are cleared, and the Lua interface is released and cleared. Returns true.
fn tutorial_registry_shutdown(reg: &AppTutorialRegistry) -> bool {
    reg.items.borrow_mut().clear();
    reg.region_dir_names.borrow_mut().clear();
    let old = reg.lua.borrow_mut().take();
    drop(old);
    true
}

/// Loads the registry from the Lua script `tutorial_registry.lua` (group 0x4A5E8EF6) when the global `tutorial_registry` is not yet a table; returns false if that fails. Runs on the main Lua thread and restores the stack afterwards.
/// `default_regions` refills the region list: entry 0 is "maxisland", then each `[n]` is set to the lower-cased `region_dir` string of the entry `{region_dir = s}`, when it is a string.
/// `tutorials` refills the list of active items: each `[guid] = {order, task_first, task_count, region_dir}` table becomes an item in the list for its lower-case `region_dir` (empty string if not a string), kept in ascending `order`. It is pushed to the front when the list is empty or the front's order is >= it, pushed to the back when the back's order is < it, and otherwise inserted before the first item with order >= it.
/// Then, for the 256 GUID slots of the preferences (indices -1 through 254), a GUID with an item makes that item inactive, and one without is zeroed. When the last non-zero slot had an item, the game's preferences are saved. Returns true.
/// Numbers are converted by truncating toward zero and kept as 32-bit values.
/// The item layout is kept loosely: `order`, and `task_first` and `task_count` packed into one 64-bit field (`task_first` in the low 32 bits, `task_count` in the high 32 bits).
pub fn tutorial_registry_init(reg: &AppTutorialRegistry) -> bool {
    fn num(d: f64) -> i32 {
        // cvttsd2si with a 64-bit destination, low 32 bits stored.
        (if d.is_nan() || d >= 9.223_372_036_854_776e18 || d < -9.223_372_036_854_776e18 {
            i64::MIN
        } else {
            d.trunc_sat::<i64>()
        })
        .trunc::<i32>()
    }
    let cur = reg.lua.borrow().clone();
    let Some(lua) = cur.or_else(|| tutorial_registry_lua_from_server(reg)) else { return false };
    let l: &dyn LuaInterface = &*lua;
    let saved_top = l.get_top();
    let ok = (|| {
        l.push_string("tutorial_registry");
        l.get_table(-10001);
        if !l.is_table(-1) {
            l.pop(1);
            if LuaHelp::load_resource_script(l, 0x4A5E_8EF6, "tutorial_registry.lua") != 0 {
                return false;
            }
            l.push_string("tutorial_registry");
            l.get_table(-10001);
            if !l.is_table(-1) {
                return false;
            }
        }
        {
            let mut names = reg.region_dir_names.borrow_mut();
            names.clear();
            names.insert(0, "maxisland".to_string());
        }
        l.push_string("default_regions");
        l.get_table(-2);
        l.push_nil();
        while l.next(-2) {
            let key = num(l.to_number(-2));
            if l.is_table(-1) {
                l.push_string("region_dir");
                l.get_table(-2);
                if l.is_string(-1) {
                    let s = l.to_string(-1).unwrap_or_default().to_ascii_lowercase();
                    reg.region_dir_names.borrow_mut().insert(key, s);
                }
                l.pop(1);
            }
            l.pop(1);
        }
        l.pop(1);
        reg.items.borrow_mut().clear();
        l.push_string("tutorials");
        l.get_table(-2);
        l.push_nil();
        while l.next(-2) {
            let id = num(l.to_number(-2));
            if l.is_table(-1) {
                let field = |name: &str| {
                    l.push_string(name);
                    l.get_table(-2);
                    let v = num(l.to_number(-1));
                    l.pop(1);
                    v
                };
                let order = field("order");
                let task_first = field("task_first");
                let task_count = field("task_count");
                l.push_string("region_dir");
                l.get_table(-2);
                let mut region = String::new();
                if l.is_string(-1) {
                    region = l.to_string(-1).unwrap_or_default().to_ascii_lowercase();
                }
                l.pop(1);
                let item = TutorialRegistry_cItem {
                    id,
                    f4: order.cast_unsigned(),
                    f8: u64::from(task_first.cast_unsigned()) | (u64::from(task_count.cast_unsigned()) << 32),
                    active: true,
                    f18: 0,
                };
                let mut items = reg.items.borrow_mut();
                let list = items.entry(region).or_default();
                let ord = |it: &TutorialRegistry_cItem| it.f4.cast_signed();
                if list.is_empty() || ord(&list[0]) >= order {
                    list.insert(0, item);
                } else if ord(list.last().unwrap()) < order {
                    list.push(item);
                } else {
                    let at = list.iter().position(|it| ord(it) >= order).unwrap();
                    list.insert(at, item);
                }
            }
            l.pop(1);
        }
        let app = av_iface::prelude::ctx().sc4();
        let prefs = app.get_preferences();
        let mut last = false;
        {
            let mut bytes = preferences_bytes(&prefs).bytes_mut();
            for k in 0..256 {
                let off = 0xf34 + 4 * k;
                let guid = i32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
                if guid == 0 {
                    continue;
                }
                if let Some(mut it) = reg.get_item(guid) {
                    it.active = false;
                    last = true;
                } else {
                    bytes[off..off + 4].copy_from_slice(&0i32.to_le_bytes());
                    last = false;
                }
            }
        }
        if last {
            app.save_preferences();
        }
        true
    })();
    // ~cStackPosSaver: SetTop(saved).
    l.set_top(saved_top);
    ok
}

/// Asks the framework's COM for the class object identified by `clsid`, requesting the advisor interface. Returns None on failure.
fn gzcom_get_class_object_advisor(clsid: u32) -> Option<Rc<dyn AdvisorInterface>> {
    av_iface::prelude::ctx().create::<dyn AdvisorInterface>(clsid)
}

/// `SL::spCCM` as CheatCodeManagerInterface (the callers test spCCM first).
fn ccm() -> Rc<dyn av_iface::sl::CheatCodeManagerInterface> {
    av_iface::prelude::ctx().ccm()
}

/// Called from init: registers the notification id with the cheat code manager, targeting this system.
fn ccm_add_notification2(sys: &AdvisorSystem, a: u32) {
    ccm().add_notification2(&sys.target(), a);
}

/// Called from init: registers a cheat code id and its text with the cheat code manager.
fn ccm_register_cheat_code(id: u32, text: &str) {
    ccm().register_cheat_code(id, text);
}

/// Called from shutdown: removes this system's notification from the cheat code manager.
fn ccm_remove_notification2(sys: &AdvisorSystem, a: u32) {
    ccm().remove_notification2(&sys.target(), a);
}

/// Called from shutdown: unregisters the cheat code id from the cheat code manager.
fn ccm_unregister_cheat_code(id: u32) {
    ccm().unregister_cheat_code(id);
}

/// `LM()->GetLanguageUtility(0)`: av_win's `value_support::language_utility` (the boot
/// installs it). The detokenizer does not test it: a missing one is a null call there.
fn language_utility() -> Rc<dyn av_win::controls::value_support::LanguageUtility> {
    av_win::controls::value_support::language_utility()
        .expect("RZ::LM()->GetLanguageUtility(0) null (the original crashes)")
}

/// Formats a number into `out` using the default language utility's number-string routine.
fn lu_make_number_string(n: i64, out: &mut EngineString) {
    let mut s = String::new();
    language_utility().make_number_string(n, &mut s);
    *out = EngineString::from_str(&s);
}

/// Formats a date into `out` using the default language utility's date-string routine.
/// The date format passes (month, day, year). The time format also passes (h, m, s) to this routine, and `MakeTimeString` is never called. This is a known quirk, kept as-is.
fn lu_make_date_string(a: i32, b: i32, c: u32, out: &mut EngineString) {
    let mut s = String::new();
    language_utility().make_date_string(a, b, c, &mut s, 0);
    *out = EngineString::from_str(&s);
}

/// Formats a money value with av_lib's `sc4_make_money_string`, using the default language utility from av_win.
fn make_money_string(v: i64, out: &mut EngineString) {
    struct Lu(Rc<dyn av_win::controls::value_support::LanguageUtility>);
    impl ::av_lib::utility::LanguageUtilityMoney for Lu {
        fn make_money_string(&self, v: i64, out: &mut EngineString, sym: Option<&EngineString>) -> bool {
            let mut s = String::new();
            let r = self.0.make_money_string(v, &mut s, sym.map(av_iface::EngineString::to_char));
            *out = EngineString::from_str(&s);
            r
        }
    }
    let lu = Lu(language_utility());
    let svc = ::av_lib::utility::UtilityServices { language_utility: Some(&lu), ..Default::default() };
    ::av_lib::utility::format_money_string(v, out, &svc);
}

/// `WCM()->SystemFont(0x68963c4c)`: the font the advisor name is fitted with.
const K_ADVISOR_NAME_FONT: i32 = 0x6896_3c4c;
/// `WCM()->DefaultText(0x5377be31)`: the ellipsis.
const K_ELLIPSIS_TEXT: i32 = 0x5377_be31;
/// The width the advisor name is fitted to (`l144.f30 = 200`).
const K_ADVISOR_NAME_WIDTH: i32 = 200;

/// Advisor-name token: the advisor's personal name is fitted to a 200-pixel-wide rect (height from the system font's line height) with the system font's ellipsis formatting, using the localised ellipsis text, then copied out.
fn advisor_name_string(adv: &Rc<dyn AdvisorInterface>, out: &mut EngineString) {
    let wcm = av_win::services::wcm().expect("RZ::WCM() null (the original crashes)");
    let font = wcm.system_font(K_ADVISOR_NAME_FONT).expect("WCM SystemFont(0x68963c4c) null (the original crashes)");
    let h = font.get_line_height();
    let rect = framework::math::Rect::new(0, 0, K_ADVISOR_NAME_WIDTH, h);
    let name = adv.get_personal_name();
    let mut text = name.to_char().as_bytes().to_vec();
    let wcm2 = av_win::services::wcm().expect("RZ::WCM() null (the original crashes)");
    let ellipsis = wcm2.default_text(K_ELLIPSIS_TEXT).expect("WCM DefaultText(0x5377be31) null (the original crashes)");
    font.format_for_ellipsis(&mut text, ellipsis.as_bytes(), &rect, false);
    *out = EngineString::from_str(&String::from_utf8_lossy(&text));
}

fn sprintf_into(out: &mut EngineString, s: &str) {
    *out = EngineString::from_str(s);
}

/// The detokenizer. `data` is the advisor system registered at init.
/// Known tokens (case-insensitive, checked in a fixed order) read the context advice or the city situation. Any other token is evaluated as `_dasd_=(<token>)` in the scripting context, with an optional 'X@' prefix choosing the format: M money, S `%i`, P percent, T time, D date.
/// On an unknown or failed token, it writes `%UNKNOWN TOKEN --<token>--%` and returns false.
pub fn g_advice_detokenizer_function(token: &EngineString, out: &mut EngineString, sys_ptr: *mut c_void) -> bool {
    // Unlike the original game, the language utility is not requested up front; it is only
    // requested where a format uses it (a getter, no side effect).
    // SAFETY: Init registers `self` (alive while registered) as the method's data.
    let sys: &AdvisorSystem = unsafe { &*(sys_ptr as *const AdvisorSystem) };
    let mut l192 = EngineString::from_str(token.to_char());
    l192.trim();
    let is = |s: &EngineString, t: &str| s.is_equal(&EngineString::from_str(t), false);
    if is(&l192, K_LINK_ID_TOKEN) || is(&l192, K_SITUATION_LINK_ID_TOKEN) {
        let (a, b) = match AdvisorSystemInterface::get_context_advice(sys) {
            None => (0, 0),
            Some(adv) => (adv.get_advisor_id(), adv.get_session_id()),
        };
        sprintf_into(out, &format!("sc4://advice/{:08x}{:08x}", a.cast_unsigned(), b.cast_unsigned()));
        return true;
    }
    let city_sm = || av_iface::prelude::ctx().try_city().and_then(|c| c.get_city_situation_manager());
    let ok = if is(&l192, K_SITUATION_TARGET_NAME_TOKEN) {
        city_sm().map(|m| *out = m.get_current_target_name()).is_some()
    } else if is(&l192, K_SITUATION_NUM_TARGETS_TOKEN) {
        city_sm().map(|m| sprintf_into(out, &format!("{}", m.get_num_targets()))).is_some()
    } else if is(&l192, K_SITUATION_TARGET_INDEX_TOKEN) {
        city_sm().map(|m| sprintf_into(out, &format!("{}", m.get_current_target_index().wrapping_add(1)))).is_some()
    } else if is(&l192, K_SITUATION_TARGETS_REMAINING_TOKEN) {
        city_sm().map(|m| sprintf_into(out, &format!("{}", m.get_num_targets_remaining()))).is_some()
    } else if is(&l192, K_SITUATION_MAYOR_RATING_TOKEN) {
        city_sm()
            .map(|m| {
                // l144 is uninitialized in the original when the call writes nothing.
                let (mut a, mut b) = (0f32, 0f32);
                m.get_situation_aura(&mut a, &mut b);
                sprintf_into(out, &format!("{:+.0}", f64::from(b)));
            })
            .is_some()
    } else if is(&l192, K_SITUATION_MAYOR_RATING_FAILURE_TOKEN) {
        match city_sm().and_then(|m| m.get_active_situation()) {
            Some(s) => {
                // l144 is uninitialized in the original when the call writes nothing.
                let (mut a, mut b) = (0f32, 0f32);
                s.get_failure_aura(&mut a, &mut b);
                sprintf_into(out, &format!("{:+.0}", f64::from(b)));
                true
            }
            None => false,
        }
    } else if is(&l192, K_SITUATION_MONEY_TOKEN) {
        city_sm()
            .map(|m| {
                let mut v = 0i64;
                m.get_situation_money(&mut v);
                sprintf_into(out, &format!("{v:+}"));
            })
            .is_some()
    } else if is(&l192, K_SITUATION_MONEY_FAILURE_TOKEN) {
        match city_sm().and_then(|m| m.get_active_situation()) {
            Some(s) => {
                // l144 is uninitialized in the original when the call writes nothing.
                let mut v = 0i64;
                s.get_failure_money(&mut v);
                sprintf_into(out, &format!("{v:+}"));
                true
            }
            None => false,
        }
    } else if is(&l192, K_ADVISOR_NAME_TOKEN) {
        match AdvisorSystemInterface::get_context_advice(sys)
            .and_then(|adv| AdvisorSystemInterface::get_advisor(sys, adv.get_advisor_id()))
        {
            Some(a) => {
                advisor_name_string(&a, out);
                true
            }
            None => false,
        }
    } else if is(&l192, K_REWARD_BUILDING_PLOP_COST) || is(&l192, K_REWARD_BUILDING_BUDGET_COST) {
        match AdvisorSystemInterface::get_context_advice(sys).and_then(|adv| adv.get_event_subject()) {
            Some(subj) => {
                // The discount for the plop cost comes from GetData1, otherwise GetData2; the
                // value is unsigned,
                // so it is zero-extended to the long long of MakeMoneyString.
                let v = if is(&l192, K_REWARD_BUILDING_PLOP_COST) { subj.get_data1() } else { subj.get_data2() };
                make_money_string(i64::from(v.cast_unsigned()), out);
                true
            }
            None => false,
        }
    } else {
        return detokenize_lua_expression(sys, l192, out);
    };
    if !ok {
        unknown_token(&l192, out);
        return false;
    }
    true
}

/// Printf-style format for unknown tokens, producing `%UNKNOWN TOKEN --<token>--%`.
fn unknown_token(tok: &EngineString, out: &mut EngineString) {
    sprintf_into(out, &format!("%UNKNOWN TOKEN --{}--%", tok.to_char()));
}

/// Fallback for tokens not matched above: evaluated as a scripting expression.
fn detokenize_lua_expression(sys: &AdvisorSystem, mut l192: EngineString, out: &mut EngineString) -> bool {
    let len = l192.strlen();
    let mut fmt: u32 = 0;
    if len >= 2 {
        let b = l192.to_char().as_bytes();
        let (c0, c1) = (b[0], b[1]);
        fmt = match c0 {
            b'M' | b'm' => 2,
            b'S' | b's' => u32::from(c1 == b'@'),
            b'P' | b'p' => 5,
            b'T' | b't' => 4,
            b'D' | b'd' => 3,
            _ => 0,
        };
        if c1 == b'@' {
            let rest = l192.to_char().get(2..).unwrap_or("").to_string();
            l192 = EngineString::from_str(&rest);
        } else {
            fmt = 0;
        }
    }
    let mut code = EngineString::from_str("_dasd_");
    code.append("=(");
    code.append(l192.to_char());
    code.append(")");
    let lua =
        AdvisorSystemInterface::get_scripting_context(sys).expect("scripting context null (the original crashes)");
    let ok = if lua.do_string(code.to_char()) == 0 {
        let top = lua.get_top();
        lua.get_global("_dasd_");
        let r = if lua.is_number(-1) {
            let n = lua.to_number(-1);
            let v = cvttsd2si_64(n);
            match fmt {
                0 => lu_make_number_string(v, out),
                4 => {
                    let s = (v.trunc::<i32>()).cast_unsigned();
                    lu_make_date_string((s % 86400 / 3600).cast_signed(), (s % 3600 / 60).cast_signed(), s % 60, out);
                }
                2 => make_money_string(v, out),
                3 => {
                    // The JulianDate holds the julian day in its eighth byte (`l144.f30 = v53`, 32
                    // bits).
                    let d = framework::date::JulianDate::from_jday((v.trunc::<i32>()).cast_unsigned());
                    lu_make_date_string(d.month().cast_signed(), d.day_of_month().cast_signed(), d.year(), out);
                }
                1 => sprintf_into(out, &format!("{}", v.trunc::<i32>())),
                5 => {
                    lu_make_number_string(v, out);
                    out.append("%");
                }
                _ => {}
            }
            true
        } else if lua.is_user_data(-1) {
            if lua.tag(-1) == AdvisorSystemInterface::get_data_tag(sys, 1) {
                // Copies the value at the top of the stack (ToUserTag); ToUserTag reads the
                // pointer stored in the
                // userdata (see release_user_tag), the tag-1 userdata holding a leaked
                // `Box<EngineString>`.
                let ud = lua.to_user_data(-1);
                assert!(!ud.is_null(), "ToUserTag of a null userdata (the original crashes)");
                // SAFETY: tag 1 userdata hold the pointer of a leaked Box<EngineString> (8 B).
                // SAFETY: the user data of a string tag holds the pointer of a leaked `EngineString` (8 B).
                let p = unsafe { *(ud as *const *const EngineString) };
                assert!(!p.is_null(), "Copy of a null cIGZString (the original crashes)");
                // SAFETY: `p` is non-null (asserted) and points at that leaked, live `EngineString`.
                *out = EngineString::from_str(unsafe { &*p }.to_char());
                true
            } else {
                false
            }
        } else if lua.is_string(-1) {
            *out = EngineString::from_str(lua.to_string(-1).as_deref().unwrap_or(""));
            true
        } else {
            false
        };
        lua.set_top(top);
        r
    } else {
        false
    };
    if !ok {
        unknown_token(&l192, out);
        return false;
    }
    true
}

impl framework::message2::MessageTarget2Interface for AdvisorSystem {
    /// Stub: the message handler for this message form is not implemented yet (R-O1-02b).
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message2(msg)
    }
}

impl Object for AdvisorSystem {
    // Interface query: returns the serializable, message-target, message-target-2 and advisor-system faces by IID. Any other IID falls back to the base unknown interface.
    // AddRef and Release come from the base implementation, with no side effect. The concrete face keyed by the class ID is this port's own: it is how the advisor window and the 3D view reach slots 27..29.
    framework::interfaces! { AdvisorSystem {
        dyn Serializable,
        dyn av_win::rz::MessageTarget,
        dyn framework::message2::MessageTarget2Interface,
        dyn AdvisorSystemInterface,
        dyn Object,
        struct AdvisorSystem,
    } }
}

/// The concrete face of [`AdvisorSystem::concrete`], keyed by the CLSID.
impl framework::object::InterfaceId for AdvisorSystem {
    const IID: u32 = CLSID_ADVISOR_SYSTEM;
}
framework::role_slot!(AdvisorSystem);

/// The message-target face's `DoMessage`: handles a message passed by reference.
impl av_win::rz::MessageTarget for AdvisorSystem {
    fn do_message(&self, msg: &mut av_win::Message) -> bool {
        self.do_message_gz(msg)
    }
}

impl AdvisorSystemInterface for AdvisorSystem {
    /// Initialises the advisor system.
    fn init(&self) -> bool {
        self.init_impl()
    }
    /// Shuts the advisor system down.
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Null advisor: returns true. Otherwise stores the advisor in the map under its ID (left unchanged if it is already that advisor), then posts notification event 0x8a09fa6a carrying the advisor. Returns true.
    fn add_advisor(&self, advisor: Option<&Rc<dyn AdvisorInterface>>) -> bool {
        let Some(a) = advisor else { return true };
        let id = a.get_id();
        let old = {
            let mut m = self.advisors.borrow_mut();
            match m.get(&id) {
                Some(cur) if Rc::ptr_eq(cur, a) => None,
                _ => {
                    // Assignment of a reference-counted handle: adds a reference to the new value and releases the old one. Kept as a real count since it is observable.
                    framework::refcount::add_ref(&**a); // Adds a reference to the advisor value.
                    m.insert(id, a.clone())
                }
            }
        };
        self.null_advisor_ids.borrow_mut().remove(&id);
        if let Some(o) = &old {
            framework::refcount::release(&**o); // Releases a reference to the advisor value.
        }
        drop(old);
        s_notify_advisor(true, &msg::AdvisorLoaded { advisor: Some(a.clone()) });
        true
    }
    /// Returns false if the advisor is absent. Otherwise sends event 0x8a09fa69 to the advisor, carrying the advisor.
    /// Collects, in event order, every event whose subscriber set holds the advisor. Then, last collected first, removes it from each set and removes any event left empty. Finally removes the map entry, releasing it, and returns true.
    fn remove_advisor(&self, advisor_id: i32) -> bool {
        let Some(adv) = self.advisors.borrow().get(&advisor_id).cloned() else { return false };
        s_notify_advisor(false, &msg::AdvisorRemoved { advisor: Some(adv.clone()) });
        let key = advisor_key(&adv);
        let hits: Vec<i32> = self
            .event_subscribers
            .borrow()
            .iter()
            .filter(|(_, set)| set.values().any(|(addr, _)| *addr == key))
            .map(|(ev, _)| *ev)
            .collect();
        {
            let mut m = self.event_subscribers.borrow_mut();
            for ev in hits.iter().rev() {
                let set = m.get_mut(ev).expect("event collected above");
                set.retain(|_, (addr, _)| *addr != key);
                if set.is_empty() {
                    m.remove(ev);
                }
            }
        }
        drop(adv);
        let old = self.advisors.borrow_mut().remove(&advisor_id);
        // Releasing the erased entry drops one reference.
        if let Some(o) = &old {
            framework::refcount::release(&**o); // Releases the advisor.
        }
        drop(old);
        true
    }
    /// Map lookup by ID, returning none when absent. Takes no extra reference.
    fn get_advisor(&self, id: i32) -> Option<Rc<dyn AdvisorInterface>> {
        self.advisors.borrow().get(&id).cloned()
    }
    /// Returns a copy of the advisor map.
    fn get_advisors(&self) -> BTreeMap<i32, Rc<dyn AdvisorInterface>> {
        self.advisors.borrow().clone()
    }
    /// Returns the system's random generator, held in a `RefCell`.
    fn get_random(&self) -> &RefCell<Random> {
        &self.random
    }
    /// Returns the scripting context, if one is set.
    fn get_scripting_context(&self) -> Option<Rc<dyn LuaInterface>> {
        self.scripting_context.borrow().clone()
    }
    /// Handles a link: trims it and reads it as two hex fields, advisor and session. If there are not exactly two fields, returns false.
    /// Advisor 0 or 29: pushes a null context advice, runs the text after the first 8 characters (advisor 0) or 16 (advisor 29) through `DoBuffer`, pops the context advice, and returns true.
    /// Otherwise, with a nonzero session, looks up the advisor and its advice by session ID. If the advice is found, passes the link's remainder (after 16 characters) to its `DoLink` and returns true. If not found, it is handled as advisor 0 (advisor 29 is already handled above).
    /// A link shorter than the offset is treated as empty here.
    fn do_link(&self, link: &EngineString) -> bool {
        let mut s = EngineString::from_str(link.to_char());
        s.trim();
        let bytes = s.to_char().as_bytes().to_vec();
        let mut pos = 0;
        let Some(a) = scan_hex8(&bytes, &mut pos) else { return false };
        let Some(b) = scan_hex8(&bytes, &mut pos) else { return false };
        let run_lua = |skip: usize| {
            AdvisorSystemInterface::push_context_advice(self, None);
            let code = bytes.get(skip..).unwrap_or(&[]);
            self.ctx().do_buffer(code, &String::from_utf8_lossy(code));
            AdvisorSystemInterface::pop_context_advice(self);
            true
        };
        match a {
            0 => run_lua(8),
            29 => run_lua(16),
            _ => {
                let advice = match AdvisorSystemInterface::get_advisor(self, a.cast_signed()) {
                    Some(adv) if b != 0 => adv.get_advice_by_session_id(b.cast_signed()),
                    _ => None,
                };
                match advice {
                    Some(advice) => {
                        let n = s.strlen();
                        let tail = n.wrapping_sub(16);
                        // Keeps the last `len - 16` characters. When that count exceeds the length, keeps the whole string.
                        let start = n.saturating_sub(tail.min(n));
                        let right = EngineString::from_str(std::str::from_utf8(&bytes[start..]).unwrap_or(""));
                        advice.do_link(&right);
                        true
                    }
                    None => run_lua(8),
                }
            }
        }
    }
    /// Sets the field `name` of the scripting `game` table to the number, and returns true.
    fn set_global_value(&self, name: &str, number: f64) -> bool {
        let ctx = self.ctx();
        ctx.get_global("game");
        ctx.push_string(name);
        ctx.push_number(number);
        ctx.set_table(-3);
        ctx.pop(1);
        true
    }
    /// Sets `game[name]` to the string as userdata, tagged with data tag 1. The port boxes a copy of the string as the userdata (see `user_data_subject`).
    fn set_global_value_string(&self, name: &str, out_string: Option<&mut EngineString>) -> bool {
        let ctx = self.ctx();
        ctx.get_global("game");
        ctx.push_string(name);
        let p = match out_string {
            Some(s) => Box::into_raw(Box::new(EngineString::from_str(s.to_char()))).cast::<c_void>(),
            None => std::ptr::null_mut(),
        };
        let tag = AdvisorSystemInterface::get_data_tag(self, 1);
        ctx.push_user_data(p, tag);
        ctx.set_table(-3);
        ctx.pop(1);
        true
    }
    /// Sets `game[name]` to the number, and `game['<name>_subject']` to the subject as userdata (data tag 0), or to null userdata when there is no subject. Returns true.
    fn set_local_value(&self, name: &str, number: f64, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        let ctx = self.ctx();
        ctx.get_global("game");
        ctx.push_string(name);
        ctx.push_number(number);
        ctx.set_table(-3);
        let key = format!("{name}_subject");
        ctx.push_string(&key);
        match subject {
            None => {
                ctx.push_user_data(std::ptr::null_mut(), 0);
            }
            Some(s) => {
                let p = Self::user_data_subject(s);
                ctx.push_user_data(p, self.data_tags.borrow()[0]);
            }
        }
        ctx.set_table(-3);
        ctx.pop(1);
        true
    }
    /// Delivers the event and subject to each subscriber of the event, in subscription (creation) order, then returns true. The live set is walked by successor. A subscriber that was dropped without being shut down is skipped and pruned.
    fn push_event(&self, event: i32, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        let mut cur: Option<u64> = None;
        loop {
            let next = {
                let m = self.event_subscribers.borrow();
                let Some(set) = m.get(&event) else { break };
                let e = match cur {
                    None => set.iter().next(),
                    Some(k) => set.range((Bound::Excluded(k), Bound::Unbounded)).next(),
                };
                e.map(|(k, (_, w))| (*k, w.clone()))
            };
            let Some((k, w)) = next else { break };
            cur = Some(k);
            match w.upgrade() {
                Some(adv) => {
                    adv.push_event(event, subject);
                }
                None => {
                    if let Some(set) = self.event_subscribers.borrow_mut().get_mut(&event) {
                        set.remove(&k);
                    }
                }
            }
        }
        true
    }
    /// Adds the advisor to the event's subscriber set, creating the event entry if needed. The set is ordered by subscription sequence. Returns true.
    /// A null advisor is not stored: only the event entry is created, since a stored null would break pushing events.
    fn subscribe_to_event(&self, event: i32, advisor: Option<&Rc<dyn AdvisorInterface>>) -> bool {
        let mut m = self.event_subscribers.borrow_mut();
        let set = m.entry(event).or_default();
        if let Some(a) = advisor {
            let key = advisor_key(a);
            if !set.values().any(|(addr, _)| *addr == key) {
                let seq = self.next_subscription_seq();
                self.put_next_subscription_seq(seq + 1);
                set.insert(seq, (key, Rc::downgrade(a)));
            }
        }
        true
    }
    /// Returns false if the event or advisor is absent. Otherwise removes the advisor from the event's set, also removing the event if its set is then empty, and returns true.
    fn unsubscribe_from_event(&self, event: i32, advisor: Option<&Rc<dyn AdvisorInterface>>) -> bool {
        let key = advisor.map_or(0, advisor_key);
        let mut m = self.event_subscribers.borrow_mut();
        let Some(set) = m.get_mut(&event) else { return false };
        let Some(seq) = set.iter().find(|(_, (addr, _))| *addr == key).map(|(k, _)| *k) else { return false };
        set.remove(&seq);
        if set.is_empty() {
            m.remove(&event);
        }
        true
    }
    /// Appends the advice (null included) to the context advice stack.
    fn push_context_advice(&self, advice: Option<&Rc<dyn AdviceInterface>>) {
        self.context_advice.borrow_mut().push(advice.cloned());
    }
    /// Returns none when the stack is empty. Otherwise removes the last advice, releasing it from the stack, and returns it to the caller.
    fn pop_context_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.context_advice.borrow_mut().pop().flatten()
    }
    /// Returns the last context advice, or none when the stack is empty.
    fn get_context_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.context_advice.borrow().last().cloned().flatten()
    }
    /// Returns the popup priority threshold for the city's difficulty level: level 2 uses one threshold, level 1 another, and other levels a third.
    fn get_advice_popup_priority_threshold(&self) -> i32 {
        let city = av_iface::prelude::ctx().city();
        let t = self.popup_priority_thresholds();
        match city.get_difficulty_level() {
            2 => t[2],
            1 => t[1],
            _ => t[0],
        }
    }
    /// Returns the data tag at the given index, with no bounds check.
    fn get_data_tag(&self, index: i32) -> i32 {
        self.data_tags.borrow()[index.wrap::<usize>()]
    }
    /// Whether a saved city is being loaded (`loading_city`).
    fn is_loading_city(&self) -> bool {
        self.loading_city()
    }
}

/// The advisor's identity: the object's address.
fn advisor_key(a: &Rc<dyn AdvisorInterface>) -> usize {
    Rc::as_ptr(a).cast::<()>() as usize
}

impl Serializable for AdvisorSystem {
    /// Serializes the advisor system: writes version 1 as a uint16, then the map size as an sint32, then for each advisor in id order writes the advisor and its id as an sint32.
    /// Returns false if the stream reports an error.
    fn write(&self, stream: &dyn OStream) -> bool {
        stream.set_uint16(1);
        // In id order, the null entries left by Read included (they count in the size).
        let mut entries: Vec<(i32, Option<Rc<dyn AdvisorInterface>>)> =
            self.advisors.borrow().iter().map(|(k, a)| (*k, Some(a.clone()))).collect();
        entries.extend(self.null_advisor_ids.borrow().iter().map(|k| (*k, None)));
        entries.sort_by_key(|e| e.0);
        stream.set_sint32(entries.len().trunc::<i32>());
        for (_, adv) in &entries {
            ::av_lib::load_save::write_serializable_rc(stream, adv.as_ref());
            let adv = adv.as_ref().expect("null advisor in the map: the original calls GetID through null");
            stream.set_sint32(adv.get_id());
        }
        !stream.get_error()
    }
    /// Deserializes the advisor system. Any version other than 1 is rejected and returns false.
    /// Otherwise reads the entry count, then for each entry reads an advisor (without adding a reference) and its id, storing the advisor in the map under that id.
    /// Returns whether the stream reported no error.
    /// If an advisor fails to read, the map is not left holding a null entry: any previous advisor under that id is released, and the id is recorded in `null_advisor_ids` so it still counts toward the size that Write saves.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        istream.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut count: i32 = 0;
        istream.get_sint32(&mut count);
        let mut left = count.cast_unsigned();
        while left != 0 {
            left -= 1;
            let adv: Option<Rc<dyn AdvisorInterface>> =
                ::av_lib::load_save::read_serializable::<dyn AdvisorInterface>(istream, false).ok().flatten();
            let mut id: i32 = 0;
            istream.get_sint32(&mut id);
            let old = if let Some(a) = adv {
                self.null_advisor_ids.borrow_mut().remove(&id);
                self.advisors.borrow_mut().insert(id, a)
            } else {
                self.null_advisor_ids.borrow_mut().insert(id);
                self.advisors.borrow_mut().remove(&id)
            };
            drop(old);
        }
        let ok = !istream.get_error();
        self.put_loading_city(ok);
        ok
    }
    framework::gzclsid! {
        /// Returns the class ID identifying the advisor system, 0x4a0dd616.
        return CLSID_ADVISOR_SYSTEM
    }
}

#[cfg(test)]
mod tests_event_order;
#[cfg(test)]
mod tests_helpers;
#[cfg(test)]
mod tests_lua_error_unwind;
#[cfg(test)]
mod tests_popup_priority_threshold;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the advisor system can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<AdvisorSystemState>();
    }

    /// Behaviour: a new system is not loading a city and has no pending reload. Why: these are the constructor defaults.
    #[test]
    fn new_system_has_constructor_defaults() {
        let s = AdvisorSystem::new();
        assert!(!s.loading_city());
        assert!(!s.reload_pending());
        assert_eq!(s.last_day_number(), 0);
        assert_eq!(s.popup_priority_thresholds(), [0; 3]);
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let s = AdvisorSystem::new();
        s.put_loading_city(true);
        assert!(s.loading_city());
        s.put_last_day_number(s.last_day_number() + 4);
        assert_eq!(s.last_day_number(), 4);
        s.put_popup_priority_thresholds([1, 2, 3]);
        assert_eq!(s.popup_priority_thresholds(), [1, 2, 3]);
    }
}
