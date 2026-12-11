//! Balloon advice: embeds the `Advice` base (see advice.rs) and adds the balloon subobject.
//! It holds the icon buffers, the balloon text, the sounds and the status flags.
//! Unlike the original game, Init registers the balloon text under `balloon_message` in the base advice's text list so that `refresh_text` would reload it. The `AdvText` in advice.rs only has a title and a message, so the pair does not fit and `refresh_text` does not reload the balloon yet
//! (pending in advice.rs).

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::sl_buffer::SLBuffer;
use av_iface::*;

use crate::advice::{Advice, AdviceVirt};
use crate::advisor_system::TablePropertyReader;
use crate::advisors_helper::ADVString;

/// Returns the class ID of this advice type.
pub const CLSID_MY_SIM_BALLOON_ADVICE: u32 = 0x6b70_efad;
/// The `AdviceInterface` interface ID that interface lookup accepts, returning this object itself.
pub const IID_ADVICE_BALLOON_QI: u32 = 0x2b72_2c71;
/// `cSLBuffer::SetResKey` of the icons (Init): PNG type 0x856ddbac, group 0xab7e5421.
pub const BALLOON_ICON_TYPE: u32 = 0x856d_dbac;
pub const BALLOON_ICON_GROUP: u32 = 0xab7e_5421;

/// Forwards the slots of AdviceInterface, Serializable and `AdviceVirt` to the `Advice` embedded
/// in `$field`. The ones the derived class overrides come as inherent methods `isc4_init`,
/// `isc4_get_trigger`, `isc4_do_link`, `isc4_update_text` and the constant `CLASS_ID`.
macro_rules! forward_sc4_advice {
    ($t:ty, $field:ident $(, kind { $($kind:tt)* })?) => {
        impl ::av_iface::AdviceInterface for $t {
            // the typed `as_*` accessors this kind of advice answers
            $($($kind)*)?
            fn as_serializable(&self) -> Option<::std::rc::Rc<dyn ::av_iface::Serializable>> {
                self.$field.as_serializable()
            }
            fn init(&self, advice_index: i32) -> bool {
                self.init(advice_index)
            }
            fn shutdown(&self) -> bool {
                self.$field.shutdown()
            }
            fn clone(&self) -> Option<::std::rc::Rc<dyn ::av_iface::AdviceInterface>> {
                self.$field.clone_advice()
            }
            fn get_mood(&self) -> i32 {
                self.$field.mood()
            }
            fn get_priority(&self) -> i32 {
                self.$field.priority()
            }
            fn get_trigger(&self) -> bool {
                self.get_trigger()
            }
            fn get_trigger_string(&self) -> ::av_iface::EngineString {
                ::av_iface::AdviceInterface::get_trigger_string(&self.$field)
            }
            fn get_guid(&self) -> i32 {
                self.$field.guid()
            }
            fn get_advisor_id(&self) -> i32 {
                self.$field.advisor_id()
            }
            fn set_advisor_id(&self, advisor_id: i32) {
                self.$field.put_advisor_id(advisor_id)
            }
            fn get_session_id(&self) -> i32 {
                self.$field.session_id()
            }
            fn set_flags(&self, flags_value: i32, enabled: bool) -> bool {
                self.$field.set_flags(flags_value, enabled)
            }
            fn check_flags(&self, mask: i32) -> bool {
                self.$field.check_flags(mask)
            }
            fn get_frequency_in_days(&self) -> i32 {
                self.$field.frequency_in_days()
            }
            fn get_time_out_in_days(&self) -> i32 {
                self.$field.time_out_in_days()
            }
            fn get_text_title(&self) -> ::av_iface::EngineString {
                ::av_iface::AdviceInterface::get_text_title(&self.$field)
            }
            fn get_text_title_guid(&self) -> i32 {
                self.$field.get_text_title_guid()
            }
            fn get_text_message(&self) -> ::av_iface::EngineString {
                ::av_iface::AdviceInterface::get_text_message(&self.$field)
            }
            fn get_text_message_guid(&self) -> i32 {
                self.$field.get_text_message_guid()
            }
            fn do_link(&self, link: &::av_iface::EngineString) -> bool {
                self.do_link(link)
            }
            fn notify_global_effect_trigger_changed(&self) {
                self.$field.notify_global_effect_trigger_changed()
            }
            fn set_event_subject(&self, subject: Option<&::std::rc::Rc<dyn ::av_iface::AdviceSubjectInterface>>) -> bool {
                self.$field.set_event_subject(subject)
            }
            fn get_event_subject(&self) -> Option<::std::rc::Rc<dyn ::av_iface::AdviceSubjectInterface>> {
                self.$field.event_subject.borrow().clone()
            }
            fn get_event_id(&self) -> i32 {
                self.$field.event_id()
            }
            fn get_command_id(&self) -> i32 {
                self.$field.command_id()
            }
            fn update_text(&self) -> bool {
                self.update_text()
            }
        }
        impl ::av_iface::Serializable for $t {
            fn write(&self, ostream: &dyn ::av_iface::OStream) -> bool {
                self.$field.write(ostream)
            }
            fn read(&self, istream: &dyn ::av_iface::IStream) -> bool {
                self.$field.read(istream)
            }
            fn get_gzclsid(&self) -> u32 {
                <$t>::CLASS_ID
            }
        }
        impl $crate::advice::AdviceVirt for $t {
            fn advice(&self) -> &$crate::advice::Advice {
                &self.$field
            }
            fn is_current(&self) -> bool {
                self.$field.is_current()
            }
            fn refresh_text(&self) -> bool {
                self.$field.refresh_text()
            }
        }
    };
}
pub(crate) use forward_sc4_advice;
use framework::cast::*;

/// MySimBalloonAdvice (sizeof 0x1a8).
pub struct MySimBalloonAdvice {
    me: Weak<MySimBalloonAdvice>,
    pub advice: Advice,
    /// The loaded icons.
    pub icons: RefCell<Vec<SLBuffer>>,
    /// The balloon text.
    pub text_balloon: RefCell<ADVString>,
    pub text_balloon_id: Cell<i32>,
    /// Status flags.
    pub status_flags: Cell<i32>,
    /// Male sound.
    pub sound_m: Cell<i32>,
    /// Female sound.
    pub sound_f: Cell<i32>,
    pub sound_chance: Cell<i32>,
}

impl MySimBalloonAdvice {
    pub const CLASS_ID: u32 = CLSID_MY_SIM_BALLOON_ADVICE;

    /// Builds the advice with the base advice constructed, the icon list empty, an empty balloon text, and the trailing scalar fields zeroed.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let v: Weak<dyn AdviceVirt> = me.clone();
            Self {
                me: me.clone(),
                advice: Advice::with_vthis(v),
                icons: RefCell::new(Vec::new()),
                text_balloon: RefCell::new(ADVString { base: ::av_lib::sl_string::SLString::new() }),
                text_balloon_id: Cell::new(0),
                status_flags: Cell::new(0),
                sound_m: Cell::new(0),
                sound_f: Cell::new(0),
                sound_chance: Cell::new(0),
            }
        })
    }

    /// Initialises the base advice. Then, from the entry at `index` in the "advices" section, loads the balloon text from `balloon_message`, the icons `balloon_icon1` through `balloon_icon9` (PNG buffers with magenta (255,0,255) set as transparent, each pushed as a copy), and the sounds.
    /// Returns false if the base init failed. Otherwise returns true if there are icons or the balloon text is non-empty. Without the entry, returns false.
    pub fn init(&self, index: i32) -> bool {
        let base_ok = self.advice.init(index);
        let sys = ctx().advisor_system();
        let lua = sys.get_scripting_context().expect("GetScriptingContext");
        let mut reader = TablePropertyReader::new(lua, "advices", index);
        if !reader.valid {
            return false;
        }
        let message = reader.get_string("balloon_message").as_str().to_string();
        self.text_balloon.borrow_mut().from_script_text(&message);
        // The original destroys the elements back to front.
        {
            let mut icons = self.icons.borrow_mut();
            while icons.pop().is_some() {}
        }
        let mut field = *b"balloon_icon0";
        for k in 0..9u8 {
            field[12] = b'1' + k;
            let name = std::str::from_utf8(&field).expect("ascii");
            if !reader.has_field(name) {
                continue;
            }
            let id = reader.get_number_str(name);
            if id == 0 {
                continue;
            }
            let mut buf = SLBuffer::new(false);
            buf.set_res_key_ids(BALLOON_ICON_TYPE, BALLOON_ICON_GROUP, id.cast_unsigned());
            if buf.load()
                && let Some(b) = buf.buffer.clone()
            {
                let c = b.convert_rgb_value_to_native(255, 0, 255);
                b.set_transparency(c);
                // push_back(cSLBuffer const&): the copy constructor (buffer AddRef, key,
                // path, color type and the bool).
                let mut copy = SLBuffer::new(buf.flag);
                copy.buffer = buf.buffer.clone();
                copy.key = buf.key;
                copy.path.copy_from(&buf.path);
                copy.color_type = buf.color_type;
                self.icons.borrow_mut().push(copy);
            }
        }
        let result = if !base_ok {
            false
        } else if !self.icons.borrow().is_empty() {
            true
        } else {
            !message.is_empty()
        };
        let snd = if reader.has_field("balloon_sound") { reader.get_number_str("balloon_sound") } else { 0 };
        self.sound_f.set(snd);
        self.sound_m.set(snd);
        if reader.has_field("balloon_sound_m") {
            self.sound_m.set(reader.get_number_str("balloon_sound_m"));
        }
        if reader.has_field("balloon_sound_f") {
            self.sound_f.set(reader.get_number_str("balloon_sound_f"));
        }
        if reader.has_field("balloon_sound_chance") {
            self.sound_chance.set(reader.get_number_str("balloon_sound_chance"));
        }
        drop(reader);
        result
    }

    /// Never triggers when the status is 4.
    /// Otherwise triggers only if status 2 or flag 2 is set, and then defers to the base advice's trigger check.
    pub fn get_trigger(&self) -> bool {
        if self.check_status_flags_impl(4) {
            return false;
        }
        if !self.check_status_flags_impl(2) && !self.advice.vt().check_flags(2) {
            return false;
        }
        self.advice.get_trigger()
    }

    /// Link handling is not overridden here; the base advice's behaviour applies.
    pub fn do_link(&self, s: &EngineString) -> bool {
        self.advice.do_link(s)
    }

    /// Delegates to the base advice's text update.
    pub fn update_text(&self) -> bool {
        self.advice.vt().refresh_text()
    }

    /// Returns the number of icon balloon entries. Each element is 0x50 bytes.
    pub fn get_icon_balloon_count_impl(&self) -> i32 {
        self.icons.borrow().len().trunc::<i32>()
    }

    /// Returns the image buffer of the i-th icon balloon, or `None` when `i` is out of range.
    pub fn get_icon_balloon_impl(&self, i: i32) -> Option<Rc<dyn BufferInterface>> {
        if i < 0 {
            return None;
        }
        self.icons.borrow().get(i.wrap::<usize>()).and_then(|b| b.buffer.clone())
    }

    /// Returns the key instance ID of the i-th icon balloon, or 0 when out of range.
    pub fn get_icon_balloon_id_impl(&self, i: i32) -> i32 {
        if i < 0 {
            return 0;
        }
        let icons = self.icons.borrow();
        let Some(b) = icons.get(i.wrap::<usize>()) else { return 0 };
        let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        b.get_res_key(&mut k);
        k.instance_id.cast_signed()
    }

    /// Returns the first sound ID when `male` is true, and the second when it is false.
    pub fn get_sound_id_impl(&self, male: bool) -> i32 {
        if male { self.sound_m.get() } else { self.sound_f.get() }
    }

    /// Sets or clears the given bits. When setting, if bit 2 is then set and `check_status_flags(16)` is true, calls the virtual `refresh_text`.
    pub fn set_status_flags_impl(&self, mask: i32, on: bool) {
        if !on {
            self.status_flags.set(self.status_flags.get() & !mask);
            return;
        }
        let v = mask | self.status_flags.get();
        self.status_flags.set(v);
        if v & 2 == 0 {
            return;
        }
        let vt = self.advice.vt();
        if !vt.check_flags(16) {
            return;
        }
        vt.refresh_text();
    }

    /// Reports whether the given status bits are set (read-only).
    pub fn check_status_flags_impl(&self, mask: i32) -> bool {
        self.status_flags.get() & mask != 0
    }
}

forward_sc4_advice!(MySimBalloonAdvice, advice, kind {
    fn as_balloon_advice(&self) -> Option<Rc<dyn MySimBalloonAdviceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn MySimBalloonAdviceInterface>)
    }
});

impl Object for MySimBalloonAdvice {
    /// The balloon interface ID returns the balloon subobject. The `AdviceInterface` ID returns this object, adding a reference through `AddRef`. Any other ID is answered by the base advice.
    /// `AddRef` and `Release` are the base advice's, with no side effects of their own.
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        match iid {
            IID_MY_SIM_BALLOON_ADVICE => Some(framework::answer!(dyn MySimBalloonAdviceInterface, self)),
            // 0x2b722c71 answers the object as an AdviceInterface (Advice's own is 0x8a09f5f5).
            IID_ADVICE_BALLOON_QI => Some(framework::answer!(dyn AdviceInterface, self)),
            _ => self.advice.base_face(iid),
        }
    }
    // the `&self` form through the self handle (the advice base answers through `vthis`)
}

impl MySimBalloonAdviceInterface for MySimBalloonAdvice {
    /// Returns this object as an `AdviceInterface`.
    fn as_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AdviceInterface>)
    }
    /// Returns this object as an `AdviceInterface`.
    fn as_advice_const(&self) -> Option<Rc<dyn AdviceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn AdviceInterface>)
    }
    /// Returns a copy of the balloon text.
    fn get_text_balloon(&self) -> EngineString {
        EngineString::from_str(self.text_balloon.borrow().base.string.as_str())
    }
    /// Returns the text balloon ID.
    fn get_text_balloon_id(&self) -> i32 {
        self.text_balloon_id.get()
    }
    /// Returns the number of icon balloon entries.
    fn get_icon_balloon_count(&self) -> i32 {
        self.get_icon_balloon_count_impl()
    }
    /// Returns the image buffer of the i-th icon balloon, or `None` when out of range.
    fn get_icon_balloon(&self, index: i32) -> Option<Rc<dyn BufferInterface>> {
        self.get_icon_balloon_impl(index)
    }
    /// Returns the key ID of the i-th icon balloon, or 0 when out of range.
    fn get_icon_balloon_id(&self, index: i32) -> i32 {
        self.get_icon_balloon_id_impl(index)
    }
    /// Returns the first sound ID when the argument is true, and the second when it is false.
    fn get_sound_id(&self, is_male: bool) -> i32 {
        self.get_sound_id_impl(is_male)
    }
    /// Returns the sound chance.
    fn get_sound_chance(&self) -> i32 {
        self.sound_chance.get()
    }
    /// Returns the raw trigger value from the base advice.
    fn get_raw_trigger(&self) -> i32 {
        i32::from(self.advice.get_raw_trigger())
    }
    /// Sets or clears the given status bits.
    fn set_status_flags(&self, bits: i32, set: bool) {
        self.set_status_flags_impl(bits, set);
    }
    /// Reports whether the given status bits are set.
    fn check_status_flags(&self, bits: i32) -> bool {
        self.check_status_flags_impl(bits)
    }
}

// Dropping the advice releases the balloon string, the icon vector and the base advice.
// Writing and reading use the base advice's serialisation.
