//! Base advice record. `refresh_text` is the only caller of [`g_convert_url_from_encoded_form`].
//! Derived advices embed this type and override `init`, `get_trigger`, `update_text`, `write`, `read` and `get_gzclsid`. The base holds a `Weak<dyn AdviceVirt>` to the most-derived object (`vthis`) and makes its virtual calls through it. No derived type overrides `set_flags`, `check_flags`, `refresh_text` or `notify_global_effect_trigger_changed`, so the base may call its own implementations directly, with the same result.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::*;

use crate::advisor_system::{TablePropertyReader, cvttsd2si_low32};
use crate::advisors_helper::ADVString;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// Class ID of the plain advice class. Derived advices override the getter.
pub const CLSID_ADVICE: u32 = 0x8a09_f5f4;
/// `InterfaceId` ID used to request the advice interface from the class object. Clone asks the class object for this interface. Querying the face with the separate advice interface id is not accepted.
pub const IID_ADVICE: u32 = 0x8a09_f5f5;
/// Version Write stores (`SetUint16(4)`) and from which Read reads the effects list.
pub const ADVICE_VERSION: u16 = 4;

/// Flag bits stored in the flags field. Names come from the Lua fields that set them.
pub const FLAG_NEWS_ONLY: i32 = 1;
pub const FLAG_CURRENT: i32 = 2;
pub const FLAG_ONCE: i32 = 4;
pub const FLAG_NO_LINK: i32 = 8;
pub const FLAG_TEXT_DIRTY: i32 = 16;
pub const FLAG_EVENT: i32 = 64;
pub const FLAG_NO_TEXT: i32 = 128;
pub const FLAG_PERSIST: i32 = 256;
pub const FLAG_TEXT_KEYS: i32 = 512;
pub const FLAG_ALWAYS_TRIGGER: i32 = 1024;
pub const FLAG_OTHER_CLASS: i32 = 2048;
pub const FLAG_NO_TIMEOUT: i32 = 32768;

/// The slots of Advice's vtable beyond AdviceInterface and Serializable, plus the access to
/// the embedded base.
pub trait AdviceVirt: AdviceInterface + Serializable {
    fn advice(&self) -> &Advice;
    fn is_current(&self) -> bool;
    fn refresh_text(&self) -> bool;
}

/// Which advice string member an entry of the text list points to
/// (the original stores a pointer to it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AdvText {
    Title,
    Message,
}

/// Object layout: the `AdviceInterface` interface comes first, followed by an unknown base
/// and the `Serializable` interface.
pub struct Advice {
    /// The most-derived object, for the virtual calls.
    vthis: Weak<dyn AdviceVirt>,
    // The unknown refcount is not kept. Add and release have no effect, and the `Rc` owns the lifetime.
    /// The scalar members, behind one borrow cell; reach them through the accessors.
    st: RefCell<AdviceState>,
    // The text list holds (table field name, text) pairs.
    pub texts: RefCell<Vec<(&'static str, AdvText)>>,
    /// A string (only built and destroyed).
    pub rz_string_38: RefCell<EngineString>,
    pub title: RefCell<ADVString>,
    pub message: RefCell<ADVString>,
    /// A string: the trigger text (built only with debug functionality on).
    pub trigger_string: RefCell<EngineString>,
    /// An advice subject (owned).
    pub event_subject: RefCell<Option<Rc<dyn AdviceSubjectInterface>>>,
    /// A list of unsigned ints: global effect triggers (appended to the end, walked forward).
    pub effects: RefCell<Vec<u32>>,
}

/// Plain-data scalar members of [`Advice`]; `Send + Sync`, so it never holds a handle.
#[derive(Clone, Debug)]
pub(crate) struct AdviceState {
    pub(crate) flags: i32,
    pub(crate) advisor_id: i32,
    pub(crate) priority: i32,
    pub(crate) frequency_in_days: i32,
    pub(crate) time_out_in_days: i32,
    pub(crate) mood: i32,
    /// Index in the Lua table "advices" (Init's argument).
    pub(crate) index: i32,
    pub(crate) guid: i32,
    /// Set by Read (stream ok), cleared by Init.
    pub(crate) read_ok: bool,
    pub(crate) event_id: i32,
    pub(crate) session_id: i32,
    pub(crate) command_id: i32,
    /// Lua ref of the trigger function (-2: none).
    pub(crate) trigger_ref: i32,
}

impl AdviceState {
    /// The constructor defaults: flags 16, priority 50, frequency and timeout 30, mood 3, no trigger ref.
    fn new(session_id: i32) -> Self {
        Self {
            flags: 16,
            advisor_id: 0,
            priority: 50,
            frequency_in_days: 30,
            time_out_in_days: 30,
            mood: 3,
            index: 0,
            guid: 0,
            read_ok: false,
            event_id: 0,
            session_id,
            command_id: 0,
            trigger_ref: -2,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AdviceState>();
};

plain_state_accessors!(Advice, st, {
    flags / put_flags: i32,
    advisor_id / put_advisor_id: i32,
    priority / put_priority: i32,
    frequency_in_days / put_frequency_in_days: i32,
    time_out_in_days / put_time_out_in_days: i32,
    mood / put_mood: i32,
    /// Index in the Lua table "advices" (Init's argument).
    index / put_index: i32,
    guid / put_guid: i32,
    /// Set by Read (stream ok), cleared by Init.
    read_ok / put_read_ok: bool,
    event_id / put_event_id: i32,
    session_id / put_session_id: i32,
    command_id / put_command_id: i32,
    /// Lua ref of the trigger function (-2: none).
    trigger_ref / put_trigger_ref: i32,
});

impl Advice {
    /// Starts with the placeholder title "<UNDEFINED> title" and message "<UNDEFINED> message ", flags 16, priority 50, frequency and timeout 30, mood 3, ref -2, and the next session id. `vthis` is the object virtual calls are dispatched to: the derived object, or this one.
    pub fn with_vthis(vthis: Weak<dyn AdviceVirt>) -> Self {
        let title = ADVString::new("<UNDEFINED> title");
        let message = ADVString::new("<UNDEFINED> message ");
        let session = THREAD_STATE.with(|tls| {
            let c = &tls.s_new_session_id;
            let v = c.get().wrapping_add(1);
            c.set(v);
            v
        });
        Self {
            vthis,
            st: RefCell::new(AdviceState::new(session)),
            texts: RefCell::new(Vec::new()),
            rz_string_38: RefCell::new(EngineString::new()),
            title: RefCell::new(title),
            message: RefCell::new(message),
            trigger_string: RefCell::new(EngineString::new()),
            event_subject: RefCell::new(None),
            effects: RefCell::new(Vec::new()),
        }
    }

    /// Creates a standalone advice, with itself as the dispatch target.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Advice>| {
            let v: Weak<dyn AdviceVirt> = me.clone();
            Self::with_vthis(v)
        })
    }

    /// The most-derived object (the original's `this` with its vtable).
    pub fn vt(&self) -> Rc<dyn AdviceVirt> {
        self.vthis.upgrade().expect("cSC4Advice: object alive")
    }

    fn advisor_system() -> Rc<dyn AdvisorSystemInterface> {
        // The advisor system is also reached through the shared `sl` slot, since av_iface has no separate slot for it. No check is made before use.
        ctx().advisor_system()
    }

    /// Reads entry `index` of the Lua table `advices`.
    pub fn init(&self, index: i32) -> bool {
        self.put_index(index);
        if index == 0 {
            return false;
        }
        let lua = Self::advisor_system().get_scripting_context().expect("GetScriptingContext");
        let mut reader = TablePropertyReader::new(lua.clone(), "advices", index);
        if !reader.valid {
            return false;
        }
        let guid = reader.get_number_str("guid");
        if self.guid() != 0 && self.guid() != guid {
            return false;
        }
        self.put_guid(guid);
        self.put_priority(reader.get_number_str("priority"));
        self.put_mood(reader.get_number_str("mood"));
        self.put_frequency_in_days(reader.get_number_str("frequency"));
        self.put_time_out_in_days(reader.get_number_str("timeout"));
        let debug = || ctx().sc4().get_debug_functionality_enabled();
        if debug() {
            // "_atrg_" + "=(" (short-string immediates of Init).
            *self.trigger_string.borrow_mut() = EngineString::from_str("_atrg_=(");
        }
        let mut trigger = reader.get_string("trigger").as_str().to_string();
        if trigger.is_empty() {
            trigger = "0".to_string();
        }
        let script = format!("{} = function () return ({}); end", "_atrg_", trigger);
        if lua.do_string(&script) == 0 {
            lua.get_top();
            lua.get_global("_atrg_");
            if lua.is_function(-1) {
                self.put_trigger_ref(lua.ref_(1));
            } else {
                lua.pop(1);
            }
        }
        if debug() {
            self.trigger_string.borrow_mut().append(&format!("{trigger})"));
        }
        let vt = self.vt();
        let v = reader.get_number_str("once");
        vt.set_flags(FLAG_ONCE, v != 0);
        let v = reader.get_number_str("news_only");
        vt.set_flags(FLAG_NEWS_ONLY, v != 0);
        let v = reader.get_number_str("event");
        self.put_event_id(v);
        vt.set_flags(FLAG_EVENT, v != 0);
        self.put_command_id(reader.get_number_str("command"));
        let v = reader.get_number_str("persist");
        vt.set_flags(FLAG_PERSIST, v != 0);
        let v = reader.get_number_str("no_timeout");
        vt.set_flags(FLAG_NO_TIMEOUT, v != 0);
        let v = reader.get_number_str("class_id");
        if v != vt.get_gzclsid().cast_signed() {
            vt.set_flags(FLAG_OTHER_CLASS, true);
        }
        let top = lua.get_top();
        if reader.valid && ::av_lib::lua_help::LuaHelp::get_field(lua.as_ref(), "effects", top) {
            if lua.is_table(-1) {
                ::av_lib::lua_help::LuaHelp::read_table_as_list_u32(lua.as_ref(), &mut self.effects.borrow_mut(), -1);
            } else if lua.is_number(-1) {
                // cvttsd2si 64-bit, low half (the one float op of the sheet).
                let n = cvttsd2si_low32(lua.to_number(-1)).cast_unsigned();
                self.effects.borrow_mut().push(n);
            }
            lua.pop(1);
        }
        let message = reader.get_string("message").as_str().to_string();
        self.message.borrow_mut().from_script_text(&message);
        let title = reader.get_string("title").as_str().to_string();
        self.title.borrow_mut().from_script_text(&title);
        vt.set_flags(FLAG_NO_TEXT, message.is_empty() && title.is_empty());
        vt.set_flags(FLAG_TEXT_DIRTY, true);
        if vt.check_flags(FLAG_CURRENT) && !self.read_ok() {
            vt.refresh_text();
        }
        self.put_read_ok(false);
        self.texts.borrow_mut().clear();
        if !vt.check_flags(FLAG_NO_TEXT) {
            let mut t = self.texts.borrow_mut();
            t.push(("message", AdvText::Message));
            t.push(("title", AdvText::Title));
        }
        drop(reader);
        true
    }

    /// Clones this advice when it has an index. Creates a new object of the class reported by `get_gzclsid`, obtained from the COM class registry for the advice interface id. Calls its `init(index)`, copies the advisor id, and clones the event subject into the new object. On success the new object is returned with a reference held. The class-object reference is released at the end. Returns `None` when there is no index or any step fails.
    pub fn clone_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        if self.index() == 0 {
            return None;
        }
        let vt = self.vt();
        let n = gzcom_get_class_object_advice(vt.get_gzclsid())?;
        // l56: the subject's clone (AddRef'd by its Clone), released when the subject part ends.
        let mut copy: Option<Rc<dyn AdviceSubjectInterface>> = None;
        let out = 'body: {
            if !n.init(self.index()) {
                break 'body None;
            }
            n.set_advisor_id(vt.get_advisor_id());
            let subject = vt.get_event_subject();
            if let Some(s) = subject {
                copy = AdviceSubjectInterface::clone(s.as_ref());
                if copy.is_none() {
                    break 'body None;
                }
            }
            n.set_event_subject(copy.as_ref());
            framework::refcount::add_ref(&*n); // Adds a reference to the object being returned by clone.
            Some(n.clone())
        };
        // Kept as a real count (observable): T-Advisors-08 records the new advice's and the
        // copy's counts (the COM fakes count).
        if let Some(c) = copy.take() {
            framework::refcount::release(&*c); // Releases the class object reference.
        }
        framework::refcount::release(&*n); // Releases the reference to the new object.
        out
    }

    /// Releases the trigger function reference.
    pub fn shutdown(&self) -> bool {
        if self.trigger_ref() == -2 {
            return true;
        }
        let Some(sys) = ctx().try_advisor_system() else { return true };
        if let Some(lua) = sys.get_scripting_context() {
            lua.unref(self.trigger_ref());
        }
        self.put_trigger_ref(-2);
        true
    }

    /// Calls the trigger function with this advice as context. A boolean result is returned as is. A number counts as true when nonzero, and NaN counts as true too.
    pub fn get_raw_trigger(&self) -> bool {
        let sys = Self::advisor_system();
        let me: Rc<dyn AdviceInterface> = self.vt();
        sys.push_context_advice(Some(&me));
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        let mut r = false;
        if self.trigger_ref() != -2 {
            lua.get_ref(self.trigger_ref());
            if lua.is_function(-1) && lua.call_protected(0, 1) == 0 {
                if lua.is_boolean(-1) {
                    r = lua.to_boolean(-1);
                } else if lua.is_number(-1) {
                    r = lua.to_number(-1) != 0.0;
                }
                lua.pop(1);
            } else {
                // Built and dropped: the original formats the message and does not show it.
                let _msg = format!(
                    "cSC4Advice::GetTrigger() -- error while executing a trigger script.\n Script GUID {:X}.",
                    self.guid().cast_unsigned()
                );
            }
        }
        sys.pop_context_advice();
        r
    }

    pub fn get_trigger(&self) -> bool {
        if self.check_flags(FLAG_ALWAYS_TRIGGER) {
            return true;
        }
        if !self.get_raw_trigger() {
            return false;
        }
        !self.check_flags(FLAG_NO_TEXT)
    }

    pub fn set_flags(&self, mask: i32, on: bool) -> bool {
        let old = self.flags();
        if on {
            self.put_flags(old | mask);
            if mask & 2 != 0 {
                if self.check_flags(FLAG_TEXT_DIRTY) {
                    self.refresh_text();
                }
                if old & 2 == 0 {
                    self.notify_global_effect_trigger_changed();
                }
            }
        } else {
            self.put_flags(!mask & old);
            if mask & 2 != 0 {
                self.set_flags(FLAG_TEXT_DIRTY, true);
                if old & 2 != 0 {
                    self.notify_global_effect_trigger_changed();
                }
            }
        }
        // `(a2 >> 8) & 2`: bit 0x200, with either value of `on`.
        if (mask >> 8) & 2 != 0 {
            self.set_flags(FLAG_TEXT_DIRTY, true);
        }
        true
    }

    pub fn check_flags(&self, mask: i32) -> bool {
        self.flags() & mask == mask
    }

    pub fn is_current(&self) -> bool {
        self.check_flags(FLAG_CURRENT)
    }

    /// The instance id of the title's text key.
    pub fn get_text_title_guid(&self) -> i32 {
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        self.title.borrow().base.get_key(&mut k);
        k.instance_id.cast_signed()
    }

    pub fn get_text_message_guid(&self) -> i32 {
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        self.message.borrow().base.get_key(&mut k);
        k.instance_id.cast_signed()
    }

    /// Runs the link text as a Lua buffer, named after itself, with this advice as context. Only runs when the advice is current and linkable.
    pub fn do_link(&self, s: &EngineString) -> bool {
        if self.check_flags(FLAG_NO_LINK) {
            return true;
        }
        if !self.check_flags(FLAG_CURRENT) {
            return true;
        }
        let sys = Self::advisor_system();
        let me: Rc<dyn AdviceInterface> = self.vt();
        sys.push_context_advice(Some(&me));
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        let text = s.to_char();
        // strlen of ToChar: up to the first NUL.
        let len = text.bytes().position(|b| b == 0).unwrap_or(text.len());
        lua.do_buffer(&text.as_bytes()[..len], text);
        sys.pop_context_advice();
        true
    }

    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(ADVICE_VERSION);
        s.set_sint32(self.index());
        s.set_sint32(self.guid());
        s.set_sint32(self.flags());
        s.set_sint32(self.advisor_id());
        s.set_sint32(self.priority());
        s.set_sint32(self.frequency_in_days());
        s.set_sint32(self.time_out_in_days());
        s.set_sint32(self.mood());
        let effects = self.effects.borrow().clone();
        s.set_sint32(effects.len().trunc::<i32>());
        for e in effects {
            s.set_uint32(e);
        }
        let subj = self.event_subject.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, subj.as_ref());
        !s.get_error()
    }

    /// From version 4 on, effects are appended to the existing list rather than replacing it.
    /// The count is read as an int and decremented to zero. Returns true when the stream reports no error,
    /// and keeps that result in `read_ok`.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: `Err(StreamError)` when the stream reports an error after the record.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        {
            let mut guard = self.st.borrow_mut();
            let st = &mut *guard;
            for c in [
                &mut st.index,
                &mut st.guid,
                &mut st.flags,
                &mut st.advisor_id,
                &mut st.priority,
                &mut st.frequency_in_days,
                &mut st.time_out_in_days,
                &mut st.mood,
            ] {
                s.get_sint32(c);
            }
        }
        if version >= ADVICE_VERSION {
            let mut n = 0i32;
            s.get_sint32(&mut n);
            loop {
                let c = n;
                n = n.wrapping_sub(1);
                if c == 0 {
                    break;
                }
                let mut v = 0u32;
                s.get_uint32(&mut v);
                self.effects.borrow_mut().push(v);
            }
        }
        let old = self.event_subject.borrow_mut().take();
        drop(old);
        let subj = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.event_subject.borrow_mut() = subj;
        self.vt().set_flags(FLAG_TEXT_DIRTY, true);
        let ok = !s.get_error();
        self.put_read_ok(ok);
        if ok { Ok(()) } else { Err(::av_lib::load_save_help::LoadError::StreamError) }
    }

    /// (Re)loads the text list from the entry's fields.
    /// A missing LTEXT shows "***_`NOT_IN_TEXT_DATABASE`_*** " followed by the field.
    pub fn refresh_text(&self) -> bool {
        let texts = self.texts.borrow().clone();
        if texts.is_empty() {
            return true;
        }
        let sys = Self::advisor_system();
        let me: Rc<dyn AdviceInterface> = self.vt();
        sys.push_context_advice(Some(&me));
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        let mut reader = TablePropertyReader::new(lua, "advices", self.index());
        if reader.valid {
            for (field, which) in texts {
                let raw = reader.get_string(field).as_str().to_string();
                let text = g_convert_url_from_encoded_form_str(&raw);
                let cell = match which {
                    AdvText::Title => &self.title,
                    AdvText::Message => &self.message,
                };
                let mut adv = cell.borrow_mut();
                adv.from_script_text(&text);
                if !adv.base.load(false, false) {
                    let mut t = format!("***_NOT_IN_TEXT_DATABASE_*** {text}");
                    convert_string_encoding_1252(&mut t);
                    adv.assign(&EngineString::from_str(&t));
                }
                adv.base.convert_tokens(None, true);
                if self.check_flags(FLAG_TEXT_KEYS) {
                    let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                    adv.base.get_key(&mut k);
                    if k.instance_id != 0 {
                        let cur = adv.base.string.to_char().to_string();
                        let s =
                            format!("=text@{:08X}= {} =adv@{:08X}=", k.instance_id, cur, self.guid().cast_unsigned());
                        adv.base.string = EngineString::from_str(&s);
                    }
                }
            }
        }
        sys.pop_context_advice();
        self.set_flags(FLAG_TEXT_DIRTY, false);
        drop(reader);
        true
    }

    /// Replaces the event subject. The `Rc` handles the reference counts of the new and old values.
    pub fn set_event_subject(&self, s: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        self.set_flags(FLAG_TEXT_DIRTY, true);
        let same = match (self.event_subject.borrow().as_ref(), s) {
            (None, None) => true,
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            _ => false,
        };
        if same {
            return true;
        }
        let old = self.event_subject.replace(s.cloned());
        drop(old);
        true
    }

    /// Asserts each effect trigger on the 3D view when the advice is current, otherwise retracts it.
    pub fn notify_global_effect_trigger_changed(&self) {
        if self.effects.borrow().is_empty() {
            return;
        }
        let Some(view) = view3d() else { return };
        let current = self.check_flags(FLAG_CURRENT);
        let effects = self.effects.borrow().clone();
        for e in effects {
            if current {
                view.assert_global_effect_trigger(e);
            } else {
                view.retract_global_effect_trigger(e);
            }
        }
    }
}

/// The 3D view handle, from the shared `sl` slot filled when the 3D view is created.
fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// Fetches the class object for `clsid` from the framework's COM, asking it for the advice interface.
fn gzcom_get_class_object_advice(clsid: u32) -> Option<Rc<dyn AdviceInterface>> {
    ctx().create::<dyn AdviceInterface>(clsid)
}

/// ConvertStringEncoding(s, 1252, s) (`refresh_text)`: identity on the port's UTF-8 strings
/// (divergence documented in `my_sim_pool.rs`: only non-ASCII text differs).
fn convert_string_encoding_1252(_s: &mut String) {}

/// Decodes `%XY` escapes with two ASCII hex digits into the byte they name. A `%` needs two more bytes after it to decode. All other bytes are copied unchanged.
pub fn g_convert_url_from_encoded_form(src: &[u8]) -> Vec<u8> {
    let n = src.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < n {
        let c = src[i];
        if c == b'%' && i + 2 < n {
            let (a, b) = (src[i + 1], src[i + 2]);
            // `_DefaultRuneLocale` bit 0x1_0000 (isxdigit), only for non-negative chars.
            if a.is_ascii_hexdigit() && b.is_ascii_hexdigit() {
                // AtoUint32HexA of the two digits, truncated to char.
                let hex = |d: u8| (d as char).to_digit(16).unwrap().trunc::<u8>();
                out.push(hex(a) << 4 | hex(b));
                i += 2;
            } else {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// gConvertURLFromEndodedForm on the port's (UTF-8) strings: decoded bytes that are not UTF-8
/// become U+FFFD (divergence: EngineString is a `String` in the port).
pub fn g_convert_url_from_encoded_form_str(src: &str) -> String {
    String::from_utf8_lossy(&g_convert_url_from_encoded_form(src.as_bytes())).into_owned()
}

/// Dropping clears the effects list, releases the event subject, and frees the owned strings and text vector. Rust's member drops do this.
impl Drop for Advice {
    fn drop(&mut self) {
        self.effects.get_mut().clear();
        self.event_subject.get_mut().take();
    }
}

impl Object for Advice {
    // Answers the serializable face (after the unknown base) and the advice face at the start of the object.
    // Any other interface id gets the generic unknown face (1).
    // Each face is the most-derived object (`vthis`).
    // A derived type that keeps this `query_interface` answers with itself.
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.base_face(iid)
    }
    // The `&self` form answers too (the faces are `vthis`, no `Rc` needed): av_lib's load_save
    // still asks the serializable through a reference.
}

impl Advice {
    /// When called on the base subobject of a derived advice, the faces are the most-derived object (`vthis`). The base answers without the derived `Rc`. The derived types' `face` and `&self` `query_interface` forward here.
    pub fn base_face(&self, iid: u32) -> Option<framework::DynObj> {
        use framework::object::InterfaceId;
        let v = self.vthis.upgrade()?;
        if iid == <dyn Serializable as InterfaceId>::IID {
            return Some(framework::answer!(dyn Serializable, v));
        }
        if iid == <dyn AdviceInterface as InterfaceId>::IID {
            return Some(framework::answer!(dyn AdviceInterface, v));
        }
        if iid == <dyn Object as InterfaceId>::IID {
            return Some(framework::answer!(dyn Object, v));
        }
        None
    }
}

impl AdviceInterface for Advice {
    fn as_serializable(&self) -> Option<Rc<dyn Serializable>> {
        self.vthis.upgrade().map(|v| v as Rc<dyn Serializable>)
    }
    fn init(&self, index: i32) -> bool {
        Advice::init(self, index)
    }
    fn shutdown(&self) -> bool {
        Advice::shutdown(self)
    }
    fn clone(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.clone_advice()
    }
    /// Returns the mood field.
    fn get_mood(&self) -> i32 {
        self.mood()
    }
    /// Returns the priority field.
    fn get_priority(&self) -> i32 {
        self.priority()
    }
    /// Returns the trigger state.
    fn get_trigger(&self) -> bool {
        Advice::get_trigger(self)
    }
    /// Returns a copy of the trigger string.
    fn get_trigger_string(&self) -> EngineString {
        EngineString::from_str(self.trigger_string.borrow().as_str())
    }
    /// Returns the GUID.
    fn get_guid(&self) -> i32 {
        self.guid()
    }
    /// Returns the advisor ID.
    fn get_advisor_id(&self) -> i32 {
        self.advisor_id()
    }
    /// Sets the advisor ID.
    fn set_advisor_id(&self, new_advisor_id: i32) {
        self.put_advisor_id(new_advisor_id);
    }
    /// Returns the session ID.
    fn get_session_id(&self) -> i32 {
        self.session_id()
    }
    /// Sets or clears the given flag.
    fn set_flags(&self, flag_bits: i32, enable: bool) -> bool {
        Advice::set_flags(self, flag_bits, enable)
    }
    /// Returns whether the given flag is set.
    fn check_flags(&self, flag_bits: i32) -> bool {
        Advice::check_flags(self, flag_bits)
    }
    /// Returns how often the advice recurs, in days.
    fn get_frequency_in_days(&self) -> i32 {
        self.frequency_in_days()
    }
    /// Returns the timeout, in days.
    fn get_time_out_in_days(&self) -> i32 {
        self.time_out_in_days()
    }
    /// Returns a copy of the title text.
    fn get_text_title(&self) -> EngineString {
        EngineString::from_str(self.title.borrow().base.string.as_str())
    }
    /// Returns the GUID of the title text.
    fn get_text_title_guid(&self) -> i32 {
        Advice::get_text_title_guid(self)
    }
    /// Returns a copy of the message text.
    fn get_text_message(&self) -> EngineString {
        EngineString::from_str(self.message.borrow().base.string.as_str())
    }
    /// Returns the GUID of the message text.
    fn get_text_message_guid(&self) -> i32 {
        Advice::get_text_message_guid(self)
    }
    /// Performs the link action for the given string.
    fn do_link(&self, text: &EngineString) -> bool {
        Advice::do_link(self, text)
    }
    /// Notifies that the global effect trigger has changed.
    fn notify_global_effect_trigger_changed(&self) {
        Advice::notify_global_effect_trigger_changed(self);
    }
    /// Sets the event subject.
    fn set_event_subject(&self, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        Advice::set_event_subject(self, subject)
    }
    /// Returns the event subject without taking an extra reference.
    fn get_event_subject(&self) -> Option<Rc<dyn AdviceSubjectInterface>> {
        self.event_subject.borrow().clone()
    }
    /// Returns the event ID.
    fn get_event_id(&self) -> i32 {
        self.event_id()
    }
    /// Returns the command ID.
    fn get_command_id(&self) -> i32 {
        self.command_id()
    }
    /// Refreshes the text by calling the overridable `refresh_text`.
    fn update_text(&self) -> bool {
        self.vt().refresh_text()
    }
}

impl Serializable for Advice {
    /// Writes the advice to the output stream.
    fn write(&self, ostream: &dyn OStream) -> bool {
        Advice::write(self, ostream)
    }
    /// Reads the advice from the input stream.
    fn read(&self, istream: &dyn IStream) -> bool {
        Advice::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the class ID for advice objects.
        return CLSID_ADVICE
    }
}

impl AdviceVirt for Advice {
    fn advice(&self) -> &Advice {
        self
    }
    /// Returns whether the advice is current.
    fn is_current(&self) -> bool {
        Advice::is_current(self)
    }
    /// Refreshes the advice text.
    fn refresh_text(&self) -> bool {
        Advice::refresh_text(self)
    }
}

#[cfg(test)]
mod tests_state;

#[cfg(test)]
mod tests_map_order;

#[cfg(test)]
mod state_tests {
    use super::*;

    /// Behaviour: the plain-data state of the advice can cross threads.
    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<AdviceState>();
    }

    /// Behaviour: the constructor defaults are flags 16, priority 50, frequency and timeout 30, mood 3 and no trigger ref.
    #[test]
    fn new_state_has_constructor_defaults() {
        let s = AdviceState::new(7);
        assert_eq!((s.flags, s.priority, s.frequency_in_days, s.time_out_in_days, s.mood), (16, 50, 30, 30, 3));
        assert_eq!((s.trigger_ref, s.session_id, s.read_ok), (-2, 7, false));
    }

    /// Behaviour: setters read back and nested read-in-write arguments do not panic.
    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let a = Advice::new();
        a.put_flags(a.flags() | 0x2);
        assert_eq!(a.flags(), 18);
    }
}
