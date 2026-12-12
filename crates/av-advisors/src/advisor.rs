//! The advisor base, ported from the original game (sheet R3-O1-04a).
//!
//! `Advisor` is the base the derived advisors embed (as `DisasterManager` in av_disasters).
//! The state is in `Cell`/`RefCell` because the COM methods take `&self` and the original calls
//! back (sNotify sends synchronous messages). The virtual calls the original makes on `this`
//! (`simulate_day`, `simulate_month`, `simulate_day_events`, `update_variables`) and the subobjects
//! it passes (the advisor interface and the message target) go through the class trait
//! [`AdvisorClass`], whose defaults are the base's code; the base methods that make them take
//! `this` (docs/ARCHITECTURE-TARGET.md section 4, inheritance case 3).
//!
//! Unlike the original game, an advice reference is the index into `advices`, since the original
//! holds the reference during calls that may reallocate the vector; the event multimap is an
//! ordered `Vec` with insertion at the `upper_bound` (the iteration order of a standard multimap).

use av_api::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use av_api::*;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};

use crate::advisor_system::TablePropertyReader;

/// This exists only in Avenue: which of the advices a loaded save marked active stay active, by guid. It gets the
/// guids of the restored advices and the game's own answer (none in the original) and answers the guids kept; a
/// guid not restored is ignored. The host installs it for the mods that decide `AdvicesKeptOnLoad`.
pub type AdvicesKeptOnLoadFilter = fn(restored: &[i32], kept: &[i32]) -> Vec<i32>;

/// The installed kept-advices filter; none (the game's own answer) until the host installs one.
static ADVICES_KEPT_ON_LOAD: std::sync::RwLock<Option<AdvicesKeptOnLoadFilter>> = std::sync::RwLock::new(None);

/// This exists only in Avenue: installs the kept-advices filter, or removes it with `None`.
pub fn set_advices_kept_on_load_filter(filter: Option<AdvicesKeptOnLoadFilter>) {
    *ADVICES_KEPT_ON_LOAD.write().unwrap_or_else(std::sync::PoisonError::into_inner) = filter;
}
use crate::advisors_helper::ADVString;
use ::av_lib::load_save_help::{LoadError, MAX_VECTOR_COUNT};

/// Answers the message-target-2, serializable and advisor interface IDs; any other ID falls back to the base unknown interface.
pub const IID_IGZ_MESSAGE_TARGET2_ADVISOR: u32 = 0x452294aa;
pub const IID_IGZ_SERIALIZABLE_ADVISOR: u32 = 0xe4fda3d4;
pub const IID_IGZUNKNOWN_ADVISOR: u32 = 0x0000_0001;
pub const CLSID_ADVISOR: u32 = 0xeac9_37b4;
/// IID that Init passes to `GetClassObject` and Read to `ReadSerializable`: AdviceInterface.
pub const IID_ADVICE_COM: u32 = 0x8a09_f5f5;

/// Subscribes the four notifications at the end of init, and removes them in shutdown in the same order.
pub const ADVISOR_SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::AdvisorGuids, msg::AdvisorRefresh, msg::AdvisorTrigger, msg::AdvisorPrint];

/// Advice flags (`SetFlags` / `CheckFlags`) that the base uses.
pub const ADVICE_FLAG_ACTIVE: i32 = 0x2;
pub const ADVICE_FLAG_ONCE: i32 = 0x4;
pub const ADVICE_FLAG_NEW: i32 = 0x8;
pub const ADVICE_FLAG_EVENT: i32 = 0x40;
pub const ADVICE_FLAG_DISABLED: i32 = 0x80;
/// Advice flag 0x200: the advice text shows its keys and GUID (av_advisors advice.rs `FLAG_TEXT_KEYS`), set by the `-guids` cheat (`AdvisorGuids` 0xea917750).
pub const ADVICE_FLAG_TEXT_KEYS: i32 = 0x200;
pub const ADVICE_FLAG_FORCED: i32 = 0x400;
pub const ADVICE_FLAG_INVALID: i32 = 0x800;

/// One advice-info record, 24 bytes each, kept in a vector.
#[derive(Clone)]
pub struct AdviceInfo {
    /// Reference-counted advice object.
    pub advice: Option<Rc<dyn AdviceInterface>>,
    /// The day it can come back (deactivation: day + frequency).
    pub next_allowed_day: i32,
    /// The day on which it expires (activation: day + timeout).
    pub expire_day: i32,
    /// The month of activation.
    pub activation_month: i32,
}

/// What the whole COM object gives the base: itself as the class trait, the embedded
/// `Advisor`, and the subobjects the original passes as `this`, the advisor interface and the
/// message target.
/// Written by [`advisor_interfaces!`] for every advisor class.
pub trait AdvisorThis {
    /// The embedded Advisor.
    fn advisor_base(&self) -> &Advisor;
    /// `this` as the class trait, for the base's virtual calls.
    fn as_advisor_class(&self) -> &dyn AdvisorClass;
    /// The interface lookup (1) on `this`: the object as Object.
    fn this_unknown(&self) -> Option<Rc<dyn Object>>;
    /// The advisor interface.
    fn this_advisor(&self) -> Option<Rc<dyn AdvisorInterface>>;
    /// The message target.
    fn this_target(&self) -> Option<TargetRef>;
}

/// The virtual slots of Advisor the base calls on `this`; the defaults are Advisor's
/// code. A derived class overrides a slot by writing it (AdvisorBase's are
/// [`AdvisorBase::simulate_day`] / [`AdvisorBase::simulate_month`]).
pub trait AdvisorClass: AdvisorThis {
    /// Only the city situations advisor overrides this; for the others it is a no-op.
    fn update_my_sim_advices(&self) {}
    /// Daily simulation hook.
    fn simulate_day(&self) {
        self.advisor_base().simulate_day(self.as_advisor_class());
    }
    /// Monthly simulation hook; empty in this advisor.
    fn simulate_month(&self) {}
    /// Per-day event simulation; the utility advisor overrides it.
    fn simulate_day_events(&self) {
        self.advisor_base().simulate_day_events(self.as_advisor_class());
    }
    /// Empty in the base advisor; derived advisors override it.
    fn update_variables(&self) {}
}

/// `SL::spMS2`.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Sends the notification as a standard message: the type is set, the sender is the object's unknown interface (ID 1), and the data goes into data1. The message is sent immediately, or posted when `post` is true. Advisors and advice always provide interface 1, so the message is never skipped for a missing interface.
fn notify<M: MessageId<Data = M>>(post: bool, m: &M) {
    let ms2 = sl_ms2().expect("sNotify: SL::spMS2 null (the original does not test it)");
    if post {
        ms2.post(m, false);
    } else {
        ms2.send(m);
    }
}

/// Finds `needle` in `hay` case-sensitively; returns the position, or -1 if absent.
fn find(hay: &str, needle: &str) -> i32 {
    hay.as_bytes()
        .windows(needle.len().max(1))
        .position(|w| w == needle.as_bytes())
        .map_or(-1, framework::cast::IntCast::trunc::<i32>)
}

/// Converts the string from Windows-1252 to UTF-8 in place.
fn convert_string_encoding_1252(s: &mut EngineString) {
    let mut out = Vec::new();
    framework::xglobal::convert_string_encoding_to_utf8(s.to_char().as_bytes(), 1252, &mut out);
    *s = EngineString::from_str(&String::from_utf8_lossy(&out));
}

/// libc++ `__tree` of multimap: inserts at the `upper_bound` (after the equal keys).
fn multimap_insert(v: &mut Vec<(i32, i32)>, key: i32, val: i32) {
    let pos = v.partition_point(|&(k, _)| k <= key);
    v.insert(pos, (key, val));
}

/// One queued advice event: a code and the subject it concerns.
type AdviceEvent = (i32, Option<Rc<dyn AdviceSubjectInterface>>);

/// Plain-data scalar members of [`Advisor`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Debug)]
pub(crate) struct AdvisorState {
    /// Index of this advisor in the Lua "advisors" table.
    pub(crate) lua_index: i32,
    /// Counts months.
    pub(crate) month_count: i32,
    /// The simulation date, as a `DayNumber`.
    pub(crate) day: i32,
    /// The advisor's identifier.
    pub(crate) id: i32,
    /// Position of the cursor in `simulate_day`.
    pub(crate) advice_cursor: i32,
    /// The kind of advice.
    pub(crate) advice_type: i32,
    /// The current head animation (`None`: none).
    pub(crate) head_anim: Option<i32>,
    /// True: the male list (`heads_male`); false: the female list (`heads_female`).
    pub(crate) head_is_male: bool,
    /// Notifications of the signed message target.
    pub(crate) subscribed: bool,
}

impl Default for AdvisorState {
    fn default() -> Self {
        Self {
            lua_index: 0,
            month_count: 0,
            day: 0,
            id: 0,
            advice_cursor: 0,
            advice_type: 0,
            head_anim: None,
            head_is_male: true,
            subscribed: false,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AdvisorState>();
};

/// Advisor (sizeof 0x148).
pub struct Advisor {
    // Reference counting is handled by `Rc`, so no manual count is kept.
    /// The scalar members, behind one borrow cell; reach them through the accessors.
    st: RefCell<AdvisorState>,
    /// The caption, as an ADV string.
    pub name: RefCell<ADVString>,
    /// An ADV string used for the advisor's own name.
    pub personal_name: RefCell<ADVString>,
    /// A multimap from event to index into `advices`, in iteration order.
    pub event_map: RefCell<Vec<(i32, i32)>>,
    /// Current advices mapped to their index, ordered by priority and then by pointer.
    pub current: RefCell<CurrentAdvices>,
    /// A list of advice entries.
    pub advices: RefCell<Vec<AdviceInfo>>,
    /// A list of ints: heads with `advisor_gender` == 1.
    pub heads_male: RefCell<Vec<i32>>,
    /// A list of ints: the others.
    pub heads_female: RefCell<Vec<i32>>,
    /// A list of pairs of an int and a reference-counted advice subject; the size is kept
    /// separately.
    pub events: RefCell<Vec<AdviceEvent>>,
}

plain_state_accessors!(Advisor, st, {
    /// Index of this advisor in the Lua "advisors" table.
    lua_index / put_lua_index: i32,
    /// Counts months.
    month_count / put_month_count: i32,
    /// The simulation date, as a `DayNumber`.
    day / put_day: i32,
    /// The advisor's identifier.
    id / put_id: i32,
    /// Position of the cursor in `simulate_day`.
    advice_cursor / put_advice_cursor: i32,
    /// The kind of advice.
    advice_type / put_advice_type: i32,
    /// The current head animation (`None`: none).
    head_anim / put_head_anim: Option<i32>,
    /// True: the male list (`heads_male`); false: the female list (`heads_female`).
    head_is_male / put_head_is_male: bool,
    /// Notifications of the signed message target.
    subscribed / put_subscribed: bool,
});

impl Default for Advisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Advisor {
    /// Creates an advisor with empty names and collections and zeroed counters. The Lua index starts at -1 and one field starts at 1.
    pub fn new() -> Self {
        Self {
            st: RefCell::new(AdvisorState::default()),
            name: RefCell::new(ADVString { base: ::av_lib::sl_string::SLString::new() }),
            personal_name: RefCell::new(ADVString { base: ::av_lib::sl_string::SLString::new() }),
            event_map: RefCell::new(Vec::new()),
            current: RefCell::new(BTreeMap::new()),
            advices: RefCell::new(Vec::new()),
            heads_male: RefCell::new(Vec::new()),
            heads_female: RefCell::new(Vec::new()),
            events: RefCell::new(Vec::new()),
        }
    }

    /// Tears down the lists, vectors, advice and maps, releasing each advice. The strings are freed by Rust's drop.
    pub fn drop_d2(&self) {
        self.events.borrow_mut().clear();
        self.heads_female.borrow_mut().clear();
        self.heads_male.borrow_mut().clear();
        let v = std::mem::take(&mut *self.advices.borrow_mut());
        drop(v);
        let m = std::mem::take(&mut *self.current.borrow_mut());
        drop(m);
        self.event_map.borrow_mut().clear();
    }

    /// Returns the advisor's ID.
    pub fn get_id(&self) -> i32 {
        self.id()
    }

    /// Returns a copy of the name.
    pub fn get_name(&self) -> EngineString {
        EngineString::from_str(self.name.borrow().base.string.to_char())
    }

    /// Sets the name to a copy of the given string.
    pub fn set_name(&self, s: &EngineString) {
        self.name.borrow_mut().base.assign_gz(s);
    }

    /// Returns a copy of the personal name.
    pub fn get_personal_name(&self) -> EngineString {
        EngineString::from_str(self.personal_name.borrow().base.string.to_char())
    }

    /// Sets the personal name to a copy of the given string.
    pub fn set_personal_name(&self, s: &EngineString) {
        self.personal_name.borrow_mut().base.assign_gz(s);
    }

    /// Returns a copy of the current advices map.
    pub fn get_current_advices(&self) -> CurrentAdvices {
        self.current.borrow().clone()
    }

    /// Returns the class ID for this advisor.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_ADVISOR
    }

    fn advice_at(&self, i: usize) -> Option<Rc<dyn AdviceInterface>> {
        self.advices.borrow().get(i).and_then(|a| a.advice.clone())
    }

    /// Walks the `advisor_heads` table and sorts entries whose advisor type matches this advisor's ID into the male list (gender 1) or the female list, indexed from 1. A valid current head is kept and the function returns true. If it is invalid, it becomes the first male head if there is one, otherwise the first female head. If both lists are empty, it returns false.
    pub fn load_heads(&self) -> bool {
        let lua = ctx()
            .try_advisor_system()
            .and_then(|s| s.get_scripting_context())
            .expect("spInstance->GetScriptingContext()");
        lua.get_global("advisor_heads");
        let n = lua.get_n(-1);
        lua.pop(1);
        self.heads_male.borrow_mut().clear();
        self.heads_female.borrow_mut().clear();
        let mut i: i32 = 1;
        if n > 0 {
            loop {
                {
                    let r = TablePropertyReader::new(lua.clone(), "advisor_heads", i);
                    if r.get_number_str("advisor_type") == self.get_id() {
                        if r.get_number_str("advisor_gender") == 1 {
                            self.heads_male.borrow_mut().push(i);
                        } else {
                            self.heads_female.borrow_mut().push(i);
                        }
                    }
                }
                let prev = i;
                i = prev.wrapping_add(1);
                if prev >= n {
                    break;
                }
            }
        }
        if let Some(cur) = self.head_anim() {
            let len =
                if self.head_is_male() { self.heads_male.borrow().len() } else { self.heads_female.borrow().len() };
            if len as u64 > cur.wrap::<u64>() {
                return true;
            }
            self.put_head_anim(None);
        }
        let male = !self.heads_male.borrow().is_empty();
        if !male && self.heads_female.borrow().is_empty() {
            return false;
        }
        self.put_head_is_male(male);
        self.put_head_anim(Some(0));
        false
    }

    /// Reads caption/name into a cADVString (Init): `FromScriptText`, Load; if it failed, the converted string
    /// from 1252 is copied.
    fn load_adv_string(dst: &RefCell<ADVString>, text: &EngineString) {
        let mut d = dst.borrow_mut();
        d.from_script_text(text.to_char());
        if !d.base.load(true, false) {
            let mut t = EngineString::from_str(text.to_char());
            convert_string_encoding_1252(&mut t);
            d.base.assign_gz(&t);
        }
    }

    /// Reads the entry `advisors[index]`. The ID must match, or be 0. Loads the name (cut at "|") and personal name, and the advice type, and sends the init notification as a post. Without an `advices` table, returns false. Otherwise, it maps each advice of this type by GUID to its index and class ID, deactivates the current advices, restarts existing ones and retires those that fail, and creates the missing ones from their class IDs. While a saved city loads, the advices an installed `AdvicesKeptOnLoad` filter keeps, of those the save marked active and that are still bound, are activated again. It then rebuilds the event subscriptions, calls `load_heads`, and subscribes to the four messages.
    pub fn init(&self, this: &dyn AdvisorClass, index: i32) -> bool {
        let sys = ctx().advisor_system();
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        self.put_lua_index(index);
        let mut reader = TablePropertyReader::new(lua.clone(), "advisors", index);
        if !reader.valid {
            return false;
        }
        let advisor_id = reader.get_number_str("id");
        if !(self.id() == 0 || self.id() == advisor_id) {
            return false;
        }
        self.put_id(advisor_id);
        let caption = EngineString::from_str(reader.get_string("caption").to_char());
        Self::load_adv_string(&self.name, &caption);
        {
            let mut n = self.name.borrow_mut();
            let pos = find(n.base.string.to_char(), "|");
            if pos != -1 {
                let left = EngineString::from_str(&n.base.string.to_char()[..pos.wrap::<usize>()]);
                n.base.assign_gz(&left);
            }
        }
        let name = EngineString::from_str(reader.get_string("name").to_char());
        if name.strlen() != 0 {
            Self::load_adv_string(&self.personal_name, &name);
        }
        self.put_advice_type(reader.get_number_str("advice_type"));
        // sNotify<Advisor>(post, 0x8a09fa68, this, 0)
        notify(true, &msg::AdvisorInited { advisor: this.this_advisor(), data1: 0 });
        drop(reader);

        let valid = TablePropertyReader::new(lua.clone(), "advices", 0).valid;
        if !valid {
            return false;
        }
        // guid -> (index, class_id), std::map<unsigned, std::pair<int, int>>.
        let mut by_guid: BTreeMap<u32, (i32, i32)> = BTreeMap::new();
        lua.get_global("advices");
        let count = lua.get_n(-1);
        lua.pop(1);
        let mut i = 0;
        while i < count {
            i += 1;
            let r = TablePropertyReader::new(lua.clone(), "advices", i);
            if r.valid && r.get_number_str("type") == self.advice_type() {
                let guid = r.get_number_str("guid");
                let clsid = r.get_number_str("class_id");
                if guid != 0 && clsid != 0 {
                    by_guid.insert(guid.cast_unsigned(), (i, clsid));
                }
            }
        }
        let kept = self.advices_kept_by_load(sys.is_loading_city());
        loop {
            // erase(begin()): the node first, without a new search by the comparator.
            let first = self.current.borrow().keys().next().cloned();
            let Some(k) = first else { break };
            k.0.set_flags(ADVICE_FLAG_ACTIVE, false);
            self.current.borrow_mut().remove(&k);
        }
        notify(false, &msg::AdvisorAdvicesChanged { advisor: this.this_advisor(), data1: 0 });

        // Restarts the existing ones; those that fail go to the retirement list (indices).
        let mut retire: Vec<usize> = Vec::new();
        let n = self.advices.borrow().len();
        for k in 0..n {
            let a = self.advice_at(k).expect("cAdviceInfo without advice");
            let guid = a.get_guid().cast_unsigned();
            let Some(&(idx, _)) = by_guid.get(&guid) else {
                retire.push(k);
                continue;
            };
            if a.init(idx) {
                if a.check_flags(ADVICE_FLAG_INVALID) {
                    retire.push(k);
                }
            } else {
                a.set_flags(ADVICE_FLAG_INVALID, false);
                retire.push(k);
            }
            if !a.check_flags(ADVICE_FLAG_INVALID) {
                by_guid.remove(&guid);
            }
        }
        while let Some(k) = retire.pop() {
            let a = self.advice_at(k).expect("cAdviceInfo without advice");
            self.retire_advice(Some(&a));
            a.shutdown();
            let e = self.advices.borrow_mut().remove(k);
            drop(e);
        }
        // Creates the missing ones, in guid order.
        for &(idx, clsid) in by_guid.values() {
            // Creates the advice object for this class id.
            let Some(a) = ctx().create::<dyn AdviceInterface>(clsid.cast_unsigned()) else { continue };
            if !a.init(idx) {
                continue;
            }
            a.set_advisor_id(self.get_id());
            let info = AdviceInfo {
                advice: Some(a),
                next_allowed_day: self.day(),
                expire_day: 0,
                activation_month: self.month_count().wrapping_sub(1),
            };
            self.advices.borrow_mut().push(info);
        }
        self.reactivate_kept_advices(this, &kept);
        // Rebuilds the event -> index multimap.
        self.event_map.borrow_mut().clear();
        let n = self.advices.borrow().len().trunc::<i32>();
        let advisor = this.this_advisor();
        for k in 0..n {
            let a = self.advice_at(k.wrap::<usize>()).expect("cAdviceInfo without advice");
            if a.check_flags(ADVICE_FLAG_EVENT) {
                let ev = a.get_event_id();
                multimap_insert(&mut self.event_map.borrow_mut(), ev, k);
                sys.subscribe_to_event(ev, advisor.as_ref());
            }
        }
        self.load_heads();
        if !self.subscribed() {
            let ms2 = sl_ms2().expect("SL::spMS2");
            let t = this.this_target().expect("this+0x20");
            ADVISOR_SUBSCRIPTIONS.add(&*ms2, &t);
            self.put_subscribed(true);
        }
        true
    }

    /// This exists only in Avenue: the advices `init` keeps active. While a saved city loads (`loading`), those its
    /// save marked active, which Read put back in the active map; none otherwise, or with no filter installed. The original's `init`
    /// clears the active map, so every load drops the advisors' messages. While a city loads, an installed
    /// [`AdvicesKeptOnLoadFilter`] then picks, by guid, which of the restored advices are kept.
    fn advices_kept_by_load(&self, loading: bool) -> Vec<Rc<dyn AdviceInterface>> {
        if !loading {
            return Vec::new();
        }
        let filter = *ADVICES_KEPT_ON_LOAD.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(filter) = filter else {
            return Vec::new();
        };
        let restored: Vec<Rc<dyn AdviceInterface>> = self.current.borrow().keys().map(|k| k.0.clone()).collect();
        let guids: Vec<i32> = restored.iter().map(|a| a.get_guid()).collect();
        let kept = filter(&guids, &[]);
        restored.into_iter().filter(|a| kept.contains(&a.get_guid())).collect()
    }

    /// This exists only in Avenue: activates the kept advices again once `init` has bound the advices to the script again.
    /// Each one still in the advice list and valid goes back in the active map under its new index, with its active
    /// flag; an advice whose script entry is gone was retired and stays off. Then sends `AdvisorAdvicesChanged`.
    fn reactivate_kept_advices(&self, this: &dyn AdvisorClass, kept: &[Rc<dyn AdviceInterface>]) {
        if kept.is_empty() {
            return;
        }
        for a in kept {
            let at = self.advices.borrow().iter().position(|e| e.advice.as_ref().is_some_and(|x| Rc::ptr_eq(x, a)));
            let Some(idx) = at else { continue };
            if a.check_flags(ADVICE_FLAG_INVALID) {
                continue;
            }
            a.set_flags(ADVICE_FLAG_ACTIVE, true);
            self.current.borrow_mut().insert(AdviceKey::new(a.clone()), idx.trunc::<i32>());
        }
        notify(false, &msg::AdvisorAdvicesChanged { advisor: this.this_advisor(), data1: 0 });
    }

    /// Removes the four notifications and zeroes the two counters. Clears the current map and sends the shutdown notification immediately. Unsubscribes from each event in the event map, then shuts down and releases each advice, from last to first.
    pub fn shutdown(&self, this: &dyn AdvisorClass) -> bool {
        if self.subscribed() {
            let ms2 = sl_ms2().expect("SL::spMS2");
            let t = this.this_target().expect("this+0x20");
            ADVISOR_SUBSCRIPTIONS.remove(&*ms2, &t);
            self.put_subscribed(false);
        }
        self.put_month_count(0);
        self.put_day(0);
        let m = std::mem::take(&mut *self.current.borrow_mut());
        drop(m);
        notify(false, &msg::AdvisorAdvicesChanged { advisor: this.this_advisor(), data1: 0 });
        // Uses the advisor system's static instance, which lives until the system is destroyed. The city-shutdown path clears the other system handle first, so that handle cannot be used here.
        let sys = crate::advisor_system::instance()
            .map(|s| s as Rc<dyn AdvisorSystemInterface>)
            .or_else(|| av_iface::prelude::ctx().try_advisor_system());
        let advisor = this.this_advisor();
        let mut last = 0;
        loop {
            let first = self.event_map.borrow().first().copied();
            let Some((ev, _)) = first else { break };
            if last != ev {
                sys.as_ref().expect("cSC4AdvisorSystem::spInstance").unsubscribe_from_event(ev, advisor.as_ref());
                last = ev;
            }
            self.event_map.borrow_mut().remove(0);
        }
        loop {
            let a = {
                let v = self.advices.borrow();
                match v.last() {
                    None => break,
                    Some(e) => e.advice.clone(),
                }
            };
            a.as_ref().expect("cAdviceInfo without advice").shutdown();
            let e = self.advices.borrow_mut().pop();
            drop(e);
        }
        true
    }

    /// Returns the first advice whose GUID matches, if any.
    pub fn get_advice_by_guid(&self, guid: i32) -> Option<Rc<dyn AdviceInterface>> {
        let mut k = 0;
        while let Some(a) = self.advices.borrow().get(k).map(|e| e.advice.clone()) {
            let a = a.expect("cAdviceInfo without advice");
            if a.get_guid() == guid {
                return Some(a);
            }
            k += 1;
        }
        None
    }

    /// Returns the first advice whose session ID matches, if any.
    pub fn get_advice_by_session_id(&self, id: i32) -> Option<Rc<dyn AdviceInterface>> {
        let mut k = 0;
        while let Some(a) = self.advices.borrow().get(k).map(|e| e.advice.clone()) {
            let a = a.expect("cAdviceInfo without advice");
            if a.get_session_id() == id {
                return Some(a);
            }
            k += 1;
        }
        None
    }

    /// Kind 0 stores the current day number and runs the daily simulation. Kind 1 increments the month counter and runs the monthly simulation. Always returns true.
    pub fn simulate(&self, this: &dyn AdvisorClass, kind: i32) -> bool {
        if kind == 0 {
            let sim = ctx().simulator();
            let date = sim.get_sim_date().expect("GetSimDate");
            self.put_day(date.day_number().cast_signed());
            this.simulate_day();
            return true;
        }
        if kind != 1 {
            return true;
        }
        self.put_month_count(self.month_count().wrapping_add(1));
        this.simulate_month();
        true
    }

    /// Number of head animations in the male list when `male` is true, otherwise in the female list.
    pub fn get_head_anim_count(&self, male: bool) -> usize {
        if male { self.heads_male.borrow().len() } else { self.heads_female.borrow().len() }
    }

    /// Sets the current head index in the chosen list if it is in range, and returns true. Otherwise sets the current head to -1 and returns false.
    pub fn set_head_anim(&self, male: bool, index: i32) -> bool {
        if index >= 0 && (self.get_head_anim_count(male).trunc::<i32>()) > index {
            self.put_head_anim(Some(index));
            self.put_head_is_male(male);
            return true;
        }
        self.put_head_anim(None);
        false
    }

    /// Returns 0 without a valid current head. Otherwise reads the given field of the current head's entry, or 0 if the field is invalid.
    pub fn get_head_anim_id(&self, field: i32) -> i32 {
        let head = {
            let v = if self.head_is_male() { self.heads_male.borrow() } else { self.heads_female.borrow() };
            let Some(cur) = self.head_anim() else {
                return 0;
            };
            if v.len() as u64 <= cur.wrap::<u64>() {
                return 0;
            }
            v[cur.wrap::<usize>()]
        };
        let lua = ctx().try_advisor_system().and_then(|s| s.get_scripting_context()).expect("GetScriptingContext");
        let r = TablePropertyReader::new(lua, "advisor_heads", head);
        if !r.valid {
            return 0;
        }
        r.get_number(field)
    }

    /// Marks the advice as activated: resets its first counter to 0, sets its second counter to today plus the advice's timeout in days, sets flag 2 on and flag 8 off, and sends the activation notification as a post. If the advice has a command ID, it also posts the command notification with that ID.
    pub fn on_advice_activation(&self, this: &dyn AdvisorClass, idx: usize) {
        let a = self.advice_at(idx).expect("cAdviceInfo without advice");
        self.advices.borrow_mut()[idx].next_allowed_day = 0;
        let day = self.day();
        let t = a.get_time_out_in_days();
        self.advices.borrow_mut()[idx].expire_day = t.wrapping_add(day);
        a.set_flags(ADVICE_FLAG_ACTIVE, true);
        a.set_flags(ADVICE_FLAG_NEW, false);
        notify(true, &msg::AdviceActivated { advice: Some(a.clone()), data1: 0 });
        let cmd = a.get_command_id();
        if cmd == 0 {
            return;
        }
        // sNotify<Advisor>(post, 0x8a09fa6c, this, cmd)
        notify(true, &msg::AdvisorCommand { advisor: this.this_advisor(), data1: cmd.cast_unsigned() });
    }

    /// Marks the advice as deactivated: clears flags 0x40a. If the next-fire day is `i32::MAX`, sets it and turns on flag 4; otherwise sets it to today plus the advice's frequency in days. Resets the second counter to 0, clears the event subject, and sends the deactivation notification immediately.
    pub fn on_advice_deactivation(&self, idx: usize) {
        let a = self.advice_at(idx).expect("cAdviceInfo without advice");
        a.set_flags(0x40a, false);
        let next = if a.check_flags(ADVICE_FLAG_ONCE) {
            i32::MAX
        } else {
            let day = self.day();
            a.get_frequency_in_days().wrapping_add(day)
        };
        {
            let mut v = self.advices.borrow_mut();
            v[idx].next_allowed_day = next;
            v[idx].expire_day = 0;
        }
        a.set_event_subject(None);
        notify(false, &msg::AdviceDeactivated { advice: Some(a), data1: 0 });
    }

    /// Forced activation: calls `set_flags(flags, true)`, sets `activation_month` to the current month,
    /// clears the event subject, stores the index in the advice's slot, then runs `on_advice_activation`.
    fn force_activate(&self, this: &dyn AdvisorClass, idx: usize, a: &Rc<dyn AdviceInterface>, flags: i32) {
        a.set_flags(flags, true);
        self.advices.borrow_mut()[idx].activation_month = self.month_count();
        a.set_event_subject(None);
        self.current.borrow_mut().insert(AdviceKey::new(a.clone()), idx.trunc::<i32>());
        self.on_advice_activation(this, idx);
    }

    /// True when the trigger string does not contain `=(0)`.
    fn trigger_not_false(a: &dyn AdviceInterface) -> bool {
        find(a.get_trigger_string().to_char(), "=(0)") == -1
    }

    /// Handles a message sent to the advisor:
    /// The flag-update message sets flag 0x200 on every advice to (data1 != 0), then falls through to the reset path.
    /// The reset path copies the current advices map, clears it, sends the cleared notification, and returns the copy. Each current advice has flag 2 cleared and then set, and sends its advice notification immediately.
    /// The trigger message: if data1 equals the advisor's ID, it activates every advice that is not active or disabled and whose trigger does not contain `=(0)` (flag 0x400), then posts the flag-update message with 1. Otherwise it activates (flag 0x600) the first advice whose GUID, title or message equals data1, under the same conditions.
    /// The text message updates the text of the first advice whose GUID, title or message equals data1, using a debug string that nothing reads.
    pub fn do_message(&self, this: &dyn AdvisorClass, msg: &MessageRef) -> bool {
        let refresh = match_msg!(msg {
            msg::AdvisorGuids(m) => {
                let mut k = 0;
                while let Some(a) = self.advices.borrow().get(k).map(|e| e.advice.clone()) {
                    a.expect("cAdviceInfo without an advice").set_flags(ADVICE_FLAG_TEXT_KEYS, m.on != 0);
                    k += 1;
                }
                true
            }
            msg::AdvisorRefresh(_) => true,
            msg::AdvisorTrigger(m) => {
                self.force_advice(this, m.value.cast_signed());
                false
            }
            msg::AdvisorPrint(m) => {
                self.print_advice(m.value.cast_signed());
                false
            }
            _ => false,
        });
        if !refresh {
            return true;
        }
        let copy = std::mem::take(&mut *self.current.borrow_mut());
        notify(false, &msg::AdvisorAdvicesChanged { advisor: this.this_advisor(), data1: 0 });
        {
            let mut cur = self.current.borrow_mut();
            let old = std::mem::take(&mut *cur);
            drop(old);
            for (k, v) in copy {
                cur.entry(k).or_insert(v);
            }
        }
        let list: Vec<Rc<dyn AdviceInterface>> = self.current.borrow().keys().map(|k| k.0.clone()).collect();
        for a in &list {
            a.set_flags(ADVICE_FLAG_ACTIVE, false);
            a.set_flags(ADVICE_FLAG_ACTIVE, true);
            notify(false, &msg::AdviceActivated { advice: Some(a.clone()), data1: 0 });
        }
        true
    }

    /// If `value` equals the advisor's ID, fires every advice that is not active or disabled and whose trigger has no `=(0)` (flag 0x400), then posts the flag-update message with 1. Otherwise fires (flags 0x600) the first advice whose GUID, title or message GUID equals `value`, under the same conditions.
    fn force_advice(&self, this: &dyn AdvisorClass, value: i32) {
        if self.id() == value {
            let mut k = 0;
            while k < self.advices.borrow().len() {
                if let Some(a) = self.advice_at(k)
                    && !a.check_flags(ADVICE_FLAG_ACTIVE)
                    && !a.check_flags(ADVICE_FLAG_DISABLED)
                    && Self::trigger_not_false(&*a)
                {
                    self.force_activate(this, k, &a, ADVICE_FLAG_FORCED);
                }
                k += 1;
            }
            // Posts the message without sending it immediately. Does nothing if there is no message service.
            if let Some(ms2) = sl_ms2() {
                ms2.post(&msg::AdvisorGuids { on: 1 }, false);
            }
            return;
        }
        let n = self.advices.borrow().len();
        for k in 0..n {
            let a = self.advice_at(k).expect("cAdviceInfo without an advice");
            if a.get_guid() == value || a.get_text_title_guid() == value || a.get_text_message_guid() == value {
                if a.check_flags(ADVICE_FLAG_ACTIVE)
                    || a.check_flags(ADVICE_FLAG_DISABLED)
                    || !Self::trigger_not_false(&*a)
                {
                    return;
                }
                self.force_activate(this, k, &a, ADVICE_FLAG_FORCED | ADVICE_FLAG_TEXT_KEYS);
                return;
            }
        }
    }

    /// Updates the text of the first advice whose GUID, title or message GUID equals `value`, using a debug string that nothing reads.
    fn print_advice(&self, value: i32) {
        let n = self.advices.borrow().len();
        for k in 0..n {
            let a = self.advice_at(k).expect("cAdviceInfo without an advice");
            if a.get_guid() == value || a.get_text_title_guid() == value || a.get_text_message_guid() == value {
                a.update_text();
                let mut s = String::with_capacity(2048);
                s.push_str("------------------------------------------\n");
                let _ = writeln!(s, "-- Advice {:08x} -----------------------", a.get_guid().cast_unsigned());
                s.push_str("\t\t\t*Trigger*==\n");
                let _ = writeln!(s, "\t{}", a.get_trigger_string().to_char());
                s.push_str("\t\t\t*Title*==\n");
                let _ = writeln!(s, "\t{}", a.get_text_title().to_char());
                s.push_str("\t\t\t*Message*==\n");
                let _ = write!(s, "\t{}\n\n", a.get_text_message().to_char());
                drop(s);
                return;
            }
        }
    }

    /// Serialises the advisor: writes format version 3 as a u16, then the two strings, the fields
    /// `month_count` and `day`, the id and `advice_cursor`, then each advice (object, `expire_day`,
    /// `activation_month`, `next_allowed_day`, the active flag 2 check and its event id), then the event
    /// list (its size and each pair). Returns true only if the stream reports no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        s.set_sint32(self.lua_index());
        s.set_gz_str(&self.name.borrow().base.string);
        s.set_gz_str(&self.personal_name.borrow().base.string);
        s.set_sint32(self.month_count());
        s.set_sint32(self.day());
        s.set_sint32(self.id());
        s.set_sint32(self.advice_cursor());
        let n = self.advices.borrow().len().trunc::<i32>();
        s.set_sint32(n);
        let su = s;
        for k in 0..n.max(0).wrap::<usize>() {
            let e = self.advices.borrow()[k].clone();
            let a = e.advice.expect("cAdviceInfo without advice");
            ::av_lib::load_save::write_serializable_rc(su, Some(&a));
            s.set_sint32(e.expire_day);
            s.set_sint32(e.activation_month);
            s.set_sint32(e.next_allowed_day);
            s.set_sint8(i8::from(a.check_flags(ADVICE_FLAG_ACTIVE)));
            s.set_sint32(a.get_event_id());
        }
        let ev = self.events.borrow().clone();
        s.set_sint32(ev.len().trunc::<i32>());
        for (id, subj) in &ev {
            s.set_sint32(*id);
            ::av_lib::load_save::write_serializable_rc(su, subj.as_ref());
        }
        !s.get_error()
    }

    /// Deserialises the advisor: returns false unless the version is 3. Reads the fields that `write` wrote. Each advice is appended to the advice vector without clearing it first; active advices go into the active map and advices with a non-zero event id go into the event multimap. The list is appended to the event list. Returns true only if the stream reports no error.
    /// A null advice (failed to deserialise) marked active is not inserted into the active map, because a null key cannot be stored there and would crash. `AdviceKey` has no null key, so this crash is not reproduced.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: the cause of a failed load.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut ver: u16 = 0;
        s.get_uint16(&mut ver);
        if ver != 3 {
            return Err(LoadError::UnsupportedVersion { expected: 3, got: u32::from(ver) });
        }
        let mut v = 0;
        s.get_sint32(&mut v);
        self.put_lua_index(v);
        let mut st = EngineString::new();
        s.get_gz_str(&mut st);
        self.name.borrow_mut().base.string = st;
        let mut st = EngineString::new();
        s.get_gz_str(&mut st);
        self.personal_name.borrow_mut().base.string = st;
        {
            let mut guard = self.st.borrow_mut();
            let st = &mut *guard;
            for c in [&mut st.month_count, &mut st.day, &mut st.id, &mut st.advice_cursor] {
                s.get_sint32(c);
            }
        }
        let mut count = 0;
        s.get_sint32(&mut count);
        if count < 0 || count.cast_unsigned() > MAX_VECTOR_COUNT {
            return Err(LoadError::CountExceedsLimit { count: count.cast_unsigned(), max: MAX_VECTOR_COUNT });
        }
        let mut info = AdviceInfo { advice: None, next_allowed_day: 0, expire_day: 0, activation_month: 0 };
        while count != 0 {
            count = count.wrapping_sub(1);
            let idx = self.advices.borrow().len().trunc::<i32>();
            info.advice = None;
            info.advice = ::av_lib::load_save::read_serializable::<dyn AdviceInterface>(s, false).ok().flatten();
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            s.get_sint32(&mut info.expire_day);
            s.get_sint32(&mut info.activation_month);
            s.get_sint32(&mut info.next_allowed_day);
            self.advices.borrow_mut().push(info.clone());
            let mut active: i8 = 0;
            s.get_sint8(&mut active);
            if active != 0
                && let Some(a) = &info.advice
            {
                self.current.borrow_mut().insert(AdviceKey::new(a.clone()), idx);
            }
            let mut ev = 0;
            s.get_sint32(&mut ev);
            if ev != 0 {
                multimap_insert(&mut self.event_map.borrow_mut(), ev, idx);
            }
        }
        let mut n = 0;
        s.get_sint32(&mut n);
        while n != 0 {
            n = n.wrapping_sub(1);
            let mut id = 0;
            s.get_sint32(&mut id);
            let subj = ::av_lib::load_save::read_serializable::<dyn AdviceSubjectInterface>(s, false).ok().flatten();
            self.events.borrow_mut().push((id, subj));
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Does nothing when there are no advices, not even the event pass. Otherwise runs `(int)(n * 0.033333335f + 1.0f)` steps, each advancing the cursor `advice_cursor`, which wraps to 0 when it reaches n. An advice that is neither active (flag 2) nor an event advice (flag 0x40), with `next_allowed_day` <= day and `activation_month` < month, gets `activation_month` = month; if it has a trigger, it is put in the active map
    /// at the cursor and `on_advice_activation` runs.
    /// Then each active advice (successor taken beforehand) is checked. If it is expired (`expire_day` <= day) and not flagged 0x8000, or flagged 8, or neither flagged 0x100 nor triggered, it leaves the map and `on_advice_deactivation` runs. Otherwise, if flagged 0x10, its text is updated and an `AdviceInterface` notification (0x8a09fa66) is sent. Finally tail-calls `simulate_day_events`.
    pub fn simulate_day(&self, this: &dyn AdvisorClass) {
        let n = self.advices.borrow().len().trunc::<i32>();
        if n == 0 {
            return;
        }
        let steps = (n.to_f32_lossy()) * 0.033333335f32 + 1.0f32;
        let mut steps = steps.trunc_sat::<i32>();
        while steps != 0 {
            let mut cur = self.advice_cursor();
            if cur >= n {
                self.put_advice_cursor(0);
                cur = 0;
            }
            steps -= 1;
            let idx = cur.wrap::<usize>();
            let a = self.advice_at(idx).expect("cAdviceInfo without advice");
            if !a.check_flags(ADVICE_FLAG_ACTIVE) && !a.check_flags(ADVICE_FLAG_EVENT) {
                let (f8, f10) = {
                    let v = self.advices.borrow();
                    (v[idx].next_allowed_day, v[idx].activation_month)
                };
                let month = self.month_count();
                if f8 <= self.day() && f10 < month {
                    self.advices.borrow_mut()[idx].activation_month = month;
                    if a.get_trigger() {
                        let k = self.advice_cursor();
                        self.current.borrow_mut().insert(AdviceKey::new(a.clone()), k);
                        self.on_advice_activation(this, idx);
                    }
                }
            }
            self.put_advice_cursor(self.advice_cursor().wrapping_add(1));
        }
        let mut next = self.current.borrow().keys().next().cloned();
        while let Some(key) = next {
            next = {
                use std::ops::Bound::{Excluded, Unbounded};
                let cur = self.current.borrow();
                cur.range((Excluded(&key), Unbounded)).next().map(|(k, _)| k.clone())
            };
            // The original follows the node pointer; a node erased by a callback is UB there.
            let Some(idx) = self.current.borrow().get(&key).copied() else { continue };
            let idx = idx.wrap::<usize>();
            let (a, fc) = {
                let v = self.advices.borrow();
                (v[idx].advice.clone().expect("cAdviceInfo without advice"), v[idx].expire_day)
            };
            let expired = fc <= self.day() && !a.check_flags(ADVICE_FLAG_NO_EXPIRE);
            let keep =
                !expired && !a.check_flags(ADVICE_FLAG_NEW) && (a.check_flags(ADVICE_FLAG_STICKY) || a.get_trigger());
            if keep {
                if a.check_flags(ADVICE_FLAG_UPDATE) {
                    a.update_text();
                    notify(false, &msg::AdviceUpdated { advice: Some(a.clone()), data1: 0 });
                }
            } else {
                self.current.borrow_mut().remove(&key);
                self.on_advice_deactivation(idx);
            }
        }
        this.simulate_day_events();
    }

    /// Reads the event list's size once. For each event at the front, and each advice in the subject's range of the event multimap: an inactive advice gets `activation_month` = month and the event subject; if it has a trigger it goes into the active map and `on_advice_activation` runs. An active advice gets flag 0x10 set and, if triggered, the event subject. Then the front
    /// event is popped.
    pub fn simulate_day_events(&self, this: &dyn AdvisorClass) {
        let mut n = self.events.borrow().len();
        while n != 0 {
            n -= 1;
            let (ev, subj) = self.events.borrow().first().cloned().expect("pop_front of empty list");
            let range: Vec<i32> = self.event_map.borrow().iter().filter(|(k, _)| *k == ev).map(|(_, v)| *v).collect();
            for idx in range {
                let idx = idx.wrap::<usize>();
                let a = self.advice_at(idx).expect("cAdviceInfo without advice");
                if a.check_flags(ADVICE_FLAG_ACTIVE) {
                    a.set_flags(ADVICE_FLAG_UPDATE, true);
                    if a.get_trigger() {
                        a.set_event_subject(subj.as_ref());
                    }
                } else {
                    self.advices.borrow_mut()[idx].activation_month = self.month_count();
                    a.set_event_subject(subj.as_ref());
                    if a.get_trigger() {
                        self.current.borrow_mut().insert(AdviceKey::new(a.clone()), idx.trunc::<i32>());
                        self.on_advice_activation(this, idx);
                    }
                }
            }
            let e = self.events.borrow_mut().remove(0);
            drop(e);
        }
    }

    /// Appends the id and subject to the event list (the cloned Rc owns the reference). Always returns true.
    pub fn push_event(&self, id: i32, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        self.events.borrow_mut().push((id, subject.cloned()));
        true
    }

    /// Scans advices from last to first (size read once). Returns true if one that is not an event advice (flag 0x40) has `GetCommandID` equal to `cmd` and `GetTrigger` returns true.
    pub fn command_would_trigger(&self, cmd: u32) -> bool {
        let n = self.advices.borrow().len().trunc::<i32>();
        let mut k = n;
        while k > 0 {
            k -= 1;
            let a = self.advice_at(k.wrap::<usize>()).expect("cAdviceInfo without advice");
            if !a.check_flags(ADVICE_FLAG_EVENT) && a.get_command_id().cast_unsigned() == cmd && a.get_trigger() {
                return true;
            }
        }
        false
    }

    /// Returns false if the advice is null or not active (flag 2). Otherwise finds it in the active map by linear search, erases it and runs `on_advice_deactivation` at its index. An active advice missing from the map panics.
    pub fn retire_advice(&self, a: Option<&Rc<dyn AdviceInterface>>) -> bool {
        let Some(a) = a else { return false };
        if !a.check_flags(ADVICE_FLAG_ACTIVE) {
            return false;
        }
        // Linear search by pointer (not by the comparator): the key stored in the node.
        let key = self
            .current
            .borrow()
            .keys()
            .find(|k| Rc::ptr_eq(&k.0, a))
            .cloned()
            .expect("RetireAdvice: active advice outside +0xc0 (UB in the original)");
        let idx = self.current.borrow_mut().remove(&key).expect("node found above");
        self.on_advice_deactivation(idx.wrap::<usize>());
        true
    }
}

/// Advice flags that only `simulate_day/simulate_day_events` use.
pub const ADVICE_FLAG_UPDATE: i32 = 0x10;
pub const ADVICE_FLAG_STICKY: i32 = 0x100;
pub const ADVICE_FLAG_ON_COMMAND_RECHECK: i32 = 0x1000;
pub const ADVICE_FLAG_NO_EXPIRE: i32 = 0x8000;
/// The message that `post_self_update` posts to the advisor itself.
pub const MSG_ADVISOR_SELF_UPDATE: u32 = <msg::AdvisorSelfUpdate as MessageId>::ID;
/// `GetType` of the building OccupantInterface; the building's bool property 0xea3209f8.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
pub const PROP_ADVISOR_WATCHED: u32 = 0xea32_09f8;
/// `GetCLSID` of the advices that 0xea8ae29a re-evaluates.
pub const CLSID_ADVICE_RECHECKED: u32 = 0xaa37_1c32;

/// Subscribed to the five messages on init, in order, and unsubscribed from them on shutdown in the same order, using the message
/// target.
pub const BASE_SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::OccupantInserted, msg::OccupantRemoved, msg::CityPostInit, msg::CityInitC, msg::OrdinanceOn,];

/// AdvisorBase (sizeof 0x148): Advisor with three fields at the end.
pub struct AdvisorBase {
    pub base: Advisor,
    /// Whether an `update_variables` call is pending, as in `simulate_day`.
    pub update_variables_pending: Cell<bool>,
    /// Whether the init messages are subscribed.
    pub init_subscribed: Cell<bool>,
    /// Only the constructor writes this value.
    pub value_144: Cell<i32>,
}

impl Default for AdvisorBase {
    fn default() -> Self {
        Self::new()
    }
}

impl AdvisorBase {
    /// Builds the embedded advisor, sets `update_variables_pending` to true and `init_subscribed`
    /// to false, and sets `value_144` to 0.
    pub fn new() -> Self {
        Self {
            base: Advisor::new(),
            update_variables_pending: Cell::new(true),
            init_subscribed: Cell::new(false),
            value_144: Cell::new(0),
        }
    }

    /// Nothing beyond the embedded advisor's teardown.
    pub fn drop_d2(&self) {
        self.base.drop_d2();
    }

    /// Runs the advisor's `init`; if that fails, returns false. Sets `update_variables_pending` to true. The first time (flag `init_subscribed`), subscribes
    /// the message target to the five messages.
    pub fn init(&self, this: &dyn AdvisorClass, index: i32) -> bool {
        if !self.base.init(this, index) {
            return false;
        }
        self.update_variables_pending.set(true);
        if self.init_subscribed.get() {
            return true;
        }
        self.init_subscribed.set(true);
        let ms2 = sl_ms2().expect("SL::spMS2");
        let t = this.this_target().expect("this+0x20");
        BASE_SUBSCRIPTIONS.add(&*ms2, &t);
        true
    }

    /// Runs the advisor's shutdown and, if subscribed, unsubscribes the five messages. Always returns true.
    pub fn shutdown(&self, this: &dyn AdvisorClass) -> bool {
        self.base.shutdown(this);
        if !self.init_subscribed.get() {
            return true;
        }
        self.init_subscribed.set(false);
        let ms2 = sl_ms2().expect("SL::spMS2");
        let t = this.this_target().expect("this+0x20");
        BASE_SUBSCRIPTIONS.remove(&*ms2, &t);
        true
    }

    /// Posts a standard message with id 0xca8f3db6, Data1 = `kind` and Data2 = `guid` (zero-extended), to the message target through the message service's
    /// post-to-target call.
    pub fn post_self_update(&self, this: &dyn AdvisorClass, kind: u32, guid: u32) {
        let msg =
            framework::message2::make::<msg::AdvisorSelfUpdate>(&msg::AdvisorSelfUpdate { data1: kind, data2: guid });
        let ms2 = sl_ms2().expect("SL::spMS2");
        let t = this.this_target().expect("this+0x20");
        ms2.general_message_post_to_target(&msg, &t);
    }

    /// Message 0x99ef1142 or 0x99ef1143: a building occupant of type 0x278128a0 with bool property 0xea3209f8 set to true, that is an `BuildingOccupantInterface`, when the building-development sim is present: looks up the building key from its building type and calls `post_self_update(1, key instance)`.
    /// Message 0xca8f3db6: Data1 == 1 looks up the advice by GUID (Data2) and evaluates its trigger, ignoring the result. Unless the civic building sim's conditional status is set and bit 2 is set, it sets flag 8 and sets `update_variables_pending` to true. Data1 == 2: `GetTrigger` of every advice
    /// with flag 0x1000.
    /// Message 0xc2c09554: `post_self_update(2, 0)`. Message 0x26d31ec1: calls the virtual `update_variables`. Message 0xea8ae29a: `GetTrigger` of every advice whose serializable has class id 0xaa371c32.
    /// Then always calls the base `do_message` and returns true.
    /// Unlike the original game, the occupant is taken from the message's `Object` slot, where this port's senders place it, rather than from the void slot.
    pub fn do_message(&self, this: &dyn AdvisorClass, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::OccupantInserted(m) => self.on_building_changed(this, m.occupant),
            msg::OccupantRemoved(m) => self.on_building_changed(this, m.occupant),
            msg::AdvisorSelfUpdate(m) => {
                if m.data1 == 1 {
                    let guid = m.data2.cast_signed();
                    if let Some(a) = self.base.get_advice_by_guid(guid) {
                        a.get_trigger();
                        let civic = ctx().civic_building_sim();
                        let st = civic.get_conditional_building_status(guid.cast_unsigned());
                        if st.is_none_or(|s| s.category & 2 == 0) {
                            a.set_flags(ADVICE_FLAG_NEW, true);
                            self.update_variables_pending.set(true);
                        }
                    }
                } else if m.data1 == 2 {
                    let n = self.base.advices.borrow().len();
                    for k in 0..n {
                        if let Some(a) = self.base.advice_at(k)
                            && a.check_flags(ADVICE_FLAG_ON_COMMAND_RECHECK) {
                                a.get_trigger();
                            }
                    }
                }
            }
            msg::OrdinanceOn(_) => self.post_self_update(this, 2, 0),
            msg::CityPostInit(_) => this.update_variables(),
            msg::CityInitC(_) => {
                let n = self.base.advices.borrow().len().trunc::<i32>();
                for k in 0..n.max(0).wrap::<usize>() {
                    let a = self.base.advice_at(k).expect("cAdviceInfo without an advice");
                    if let Some(s) = a.as_serializable()
                        && s.get_gzclsid() == CLSID_ADVICE_RECHECKED {
                            a.get_trigger();
                        }
                }
            }
            _ => {}
        });
        self.base.do_message(this, msg);
        true
    }

    /// Message 0x99ef1142 or 0x99ef1143: a building occupant of type 0x278128a0 with bool property 0xea3209f8 set to true, that is an `BuildingOccupantInterface`, when the building-development sim is present: looks up the building key from its building type and calls `post_self_update(1, key instance)`.
    /// The occupant is taken from the message's `Object` slot, where this port's senders place it, not from the void slot.
    fn on_building_changed(&self, this: &dyn AdvisorClass, occupant: Option<Rc<dyn OccupantInterface>>) {
        let occ = occupant.expect("GetVoid1 null: the original crashes");
        if occ.get_type() != OCCUPANT_TYPE_BUILDING {
            return;
        }
        let mut watched = false;
        if let Some(h) = occ.as_property_holder() {
            get_property_bool(h.as_ref(), PROP_ADVISOR_WATCHED, &mut watched);
        }
        if !watched {
            return;
        }
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        if let Some(bo) = occ.as_building_occupant()
            && let Some(sim) = ctx().try_building_development_sim()
        {
            let ty = bo.get_building_type();
            if sim.get_building_key_from_type(ty.cast_unsigned(), &mut key) {
                self.post_self_update(this, 1, key.instance_id);
            }
        }
    }

    /// Runs the virtual `update_variables` if an update is pending, then the advisor's `simulate_day`.
    pub fn simulate_day(&self, this: &dyn AdvisorClass) {
        if self.update_variables_pending.get() {
            this.update_variables();
            self.update_variables_pending.set(false);
        }
        self.base.simulate_day(this);
    }

    /// Tail-calls the virtual `update_variables`.
    pub fn simulate_month(&self, this: &dyn AdvisorClass) {
        this.update_variables();
    }
}

use av_iface::get_property_value as get_property_bool;

/// The COM faces of an advisor class. `impl Object`: interface answers IIDs 0x452294aa (the message target), 0xe4fda3d4 (another subobject) and 0xca09f544 (the advisor interface), and anything else falls back to the base object; `AddRef` and Release are the base's and have no side effect. `impl Serializable`: Write and Read of the base, and `GetCLSID` of the class. `impl AdvisorInterface`: Init and Shutdown of the class, the rest of the base, and `RetireAdvice` of the class when the third argument is
/// `retire_advice`. Also [`AdvisorThis`].
/// `$($f).+` is the path to the embedded `Advisor`. The class has `me: Weak<Self>`, `init`, `shutdown`, `get_gzclsid` and an `impl AdvisorClass`. A class whose interface lookup compares more IIDs first lists them after `faces:`.
macro_rules! advisor_interfaces {
    ($t:ty, $($f:ident).+) => {
        $crate::advisor::advisor_interfaces!(@faces $t, [$($f).+], [], |s, a| s.$($f).+.retire_advice(a));
    };
    ($t:ty, $($f:ident).+, retire_advice) => {
        $crate::advisor::advisor_interfaces!(@faces $t, [$($f).+], [], |s, a| <$t>::retire_advice(s, a));
    };
    ($t:ty, $($f:ident).+, faces: [$($extra:tt)*]) => {
        $crate::advisor::advisor_interfaces!(@faces $t, [$($f).+], [$($extra)*], |s, a| s.$($f).+.retire_advice(a));
    };
    (@faces $t:ty, [$($f:ident).+], [$($extra:tt)*], |$s:ident, $a:ident| $retire:expr) => {
        impl ::av_api::Object for $t {
            // The class's own IID comparisons are made first in the interface lookup.
            framework::interfaces! { $t {
                $($extra)*
                dyn ::framework::message2::MessageTarget2Interface,
                dyn ::av_api::Serializable,
                dyn ::av_api::AdvisorInterface,
                dyn ::av_api::Object,
            } }
        }

        impl $crate::advisor::AdvisorThis for $t {
            fn advisor_base(&self) -> &$crate::advisor::Advisor {
                &self.$($f).+
            }
            fn as_advisor_class(&self) -> &dyn $crate::advisor::AdvisorClass {
                self
            }
            fn this_unknown(&self) -> Option<::std::rc::Rc<dyn ::av_api::Object>> {
                self.me.upgrade().map(|r| r as ::std::rc::Rc<dyn ::av_api::Object>)
            }
            fn this_advisor(&self) -> Option<::std::rc::Rc<dyn ::av_api::AdvisorInterface>> {
                self.me.upgrade().map(|r| r as ::std::rc::Rc<dyn ::av_api::AdvisorInterface>)
            }
            fn this_target(&self) -> Option<::framework::message2::TargetRef> {
                self.me.upgrade().map(|r| r as ::framework::message2::TargetRef)
            }
        }

        impl ::av_api::Serializable for $t {
            /// Forwards `write` to the advisor's serialisation write.
            fn write(&self, stream: &dyn ::av_api::OStream) -> bool {
                self.$($f).+.write(stream)
            }
            /// Forwards `read` to the advisor's serialisation read.
            fn read(&self, stream: &dyn ::av_api::IStream) -> bool {
                self.$($f).+.read(stream)
            }
            fn get_gzclsid(&self) -> u32 {
                <$t>::get_gzclsid(self)
            }
        }

        impl ::av_api::AdvisorInterface for $t {
            fn init(&self, index: i32) -> bool {
                <$t>::init(self, index)
            }
            fn shutdown(&self) -> bool {
                <$t>::shutdown(self)
            }
            fn get_id(&self) -> i32 { self.$($f).+.get_id() }
            fn get_name(&self) -> ::av_api::EngineString { self.$($f).+.get_name() }
            fn set_name(&self, name: &::av_api::EngineString) { self.$($f).+.set_name(name) }
            fn get_personal_name(&self) -> ::av_api::EngineString { self.$($f).+.get_personal_name() }
            fn set_personal_name(&self, name: &::av_api::EngineString) { self.$($f).+.set_personal_name(name) }
            fn get_current_advices(&self) -> ::av_api::CurrentAdvices { self.$($f).+.get_current_advices() }
            fn get_current_advices_nonconst(&self) -> ::av_api::CurrentAdvices { self.$($f).+.get_current_advices() }
            fn get_advice_by_guid(&self, guid: i32) -> Option<::std::rc::Rc<dyn ::av_api::AdviceInterface>> {
                self.$($f).+.get_advice_by_guid(guid)
            }
            fn get_advice_by_session_id(&self, id: i32) -> Option<::std::rc::Rc<dyn ::av_api::AdviceInterface>> {
                self.$($f).+.get_advice_by_session_id(id)
            }
            /// `simulate(kind)` dispatches through this class's slots.
            fn simulate(&self, kind: i32) -> bool { self.$($f).+.simulate(self, kind) }
            fn get_head_anim_count(&self, male: bool) -> usize { self.$($f).+.get_head_anim_count(male) }
            fn set_head_anim(&self, male: bool, index: i32) -> bool { self.$($f).+.set_head_anim(male, index) }
            fn get_head_anim_id(&self, field: i32) -> i32 { self.$($f).+.get_head_anim_id(field) }
            fn push_event(&self, id: i32, subject: Option<&::std::rc::Rc<dyn ::av_api::AdviceSubjectInterface>>) -> bool {
                self.$($f).+.push_event(id, subject)
            }
            fn command_would_trigger(&self, command: u32) -> bool { self.$($f).+.command_would_trigger(command) }
            fn retire_advice(&self, advice: Option<&::std::rc::Rc<dyn ::av_api::AdviceInterface>>) -> bool {
                let $s = self;
                let $a = advice;
                $retire
            }
            /// The class's version, when it has one ([`AdvisorClass::update_my_sim_advices`]).
            fn update_my_sim_advices(&self) {
                <$t as $crate::advisor::AdvisorClass>::update_my_sim_advices(self)
            }
        }
    };
}
pub(crate) use advisor_interfaces;
use framework::cast::*;

/// The advisor is a COM class (CLSID 0xeac937b4) whose factory builds a new 0x148-byte object via its constructor. `Advisor` is the base that derived classes embed; this struct is the whole object, with `me` for the faces.
pub struct AdvisorObject {
    me: Weak<AdvisorObject>,
    pub base: Advisor,
}

impl AdvisorObject {
    /// Constructs the advisor through its constructor.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), base: Advisor::new() })
    }
    pub fn init(&self, index: i32) -> bool {
        self.base.init(self, index)
    }
    pub fn shutdown(&self) -> bool {
        self.base.shutdown(self)
    }
    pub fn get_gzclsid(&self) -> u32 {
        self.base.get_gzclsid()
    }
}

/// The slots are Advisor's (the trait defaults).
impl AdvisorClass for AdvisorObject {}

/// Forwarded to the advisor's message handler.
impl framework::message2::MessageTarget2Interface for AdvisorObject {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(self, msg)
    }
}

advisor_interfaces!(AdvisorObject, base);

/// The base advisor is a COM class (CLSID 0xca09f543); its factory builds a new base-advisor object.
pub struct AdvisorBaseObject {
    me: Weak<AdvisorBaseObject>,
    pub base: AdvisorBase,
}

impl AdvisorBaseObject {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { me: me.clone(), base: AdvisorBase::new() })
    }
    pub fn init(&self, index: i32) -> bool {
        self.base.init(self, index)
    }
    pub fn shutdown(&self) -> bool {
        self.base.shutdown(self)
    }
    /// This class does not override it.
    pub fn get_gzclsid(&self) -> u32 {
        self.base.base.get_gzclsid()
    }
}

impl AdvisorClass for AdvisorBaseObject {
    /// Calls `simulate_day`.
    fn simulate_day(&self) {
        self.base.simulate_day(self);
    }
    /// Simulates one month by calling `simulate_month` on the base advisor.
    fn simulate_month(&self) {
        self.base.simulate_month(self);
    }
    // Updates the advisor's variables. This is empty by default.
}

/// Forwarded to the base advisor's message handler.
impl framework::message2::MessageTarget2Interface for AdvisorBaseObject {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(self, msg)
    }
}

advisor_interfaces!(AdvisorBaseObject, base.base);

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod tests_activation;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the base advisor can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<AdvisorState>();
    }

    /// Behaviour: a new advisor starts with the constructor defaults. Why: the head animation is "none" and the male list is selected.
    #[test]
    fn new_advisor_has_constructor_defaults() {
        let a = Advisor::new();
        assert_eq!((a.lua_index(), a.month_count(), a.day(), a.id()), (0, 0, 0, 0));
        assert_eq!((a.advice_cursor(), a.advice_type()), (0, 0));
        assert_eq!((a.head_anim(), a.head_is_male(), a.subscribed()), (None, true, false));
    }

    /// Behaviour: setters read back and a setter whose argument reads the same member does not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let a = Advisor::new();
        a.put_day(41);
        a.put_day(a.day() + 1);
        assert_eq!(a.day(), 42);
        a.put_head_anim(Some(3));
        assert_eq!(a.head_anim(), Some(3));
    }
}
