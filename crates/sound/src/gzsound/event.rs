//! The message the sound system queues and hands to the registered event handlers.
//! It is a standard message (a type id of -615303109, four data words, and optional string and unknown-pointer payloads) plus an event id. The event overrides the generic void, unknown-pointer and extra accessors with stubs, so events carry integers, an optional string and an optional unknown pointer only.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com::{DynObj, Object};
use crate::ids;
use framework::cast::*;

/// One sound event.
pub struct SndEvent {
    /// StandardMessage type (always the sound-system message id).
    msg_type: Cell<u32>,
    event_id: Cell<u32>,
    has_event_id: Cell<bool>,
    data: [Cell<u64>; 4],
    has_data: [Cell<bool>; 4],
    string: RefCell<Option<String>>,
    unknown: RefCell<Option<Rc<dyn Object>>>,
}

impl SndEvent {
    /// `SndEventStd()` (EventCreate(iid, &out)).
    pub fn new() -> Rc<Self> {
        Rc::new(SndEvent {
            msg_type: Cell::new(ids::MSG_SNDSYS_EVENT),
            event_id: Cell::new(0),
            has_event_id: Cell::new(false),
            data: Default::default(),
            has_data: Default::default(),
            string: RefCell::new(None),
            unknown: RefCell::new(None),
        })
    }

    /// `SndEventStd(event_id`, d1, d2, d3, d4) (`EventCreate` with arguments).
    pub fn with_data(event_id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Rc<Self> {
        let e = Self::new();
        e.set_event_id(event_id);
        e.set_data(0, u64::from(d1));
        e.set_data(1, u64::from(d2));
        e.set_data(2, u64::from(d3));
        e.set_data(3, u64::from(d4));
        e
    }

    pub fn msg_type(&self) -> u32 {
        self.msg_type.get()
    }
    pub fn set_msg_type(&self, t: u32) {
        self.msg_type.set(t);
    }
    pub fn has_event_id(&self) -> bool {
        self.has_event_id.get()
    }
    pub fn event_id(&self) -> u32 {
        self.event_id.get()
    }
    pub fn set_event_id(&self, id: u32) {
        self.event_id.set(id);
        self.has_event_id.set(true);
    }
    /// `GetDataN` (n = 0..3 for Data1..Data4).
    pub fn data(&self, n: usize) -> u64 {
        self.data[n].get()
    }
    /// The low 32 bits of `DataN`, as the handlers read it into an `int`.
    pub fn data_u32(&self, n: usize) -> u32 {
        self.data[n].get().trunc::<u32>()
    }
    pub fn has_data(&self, n: usize) -> bool {
        self.has_data[n].get()
    }
    /// `SetDataN`.
    pub fn set_data(&self, n: usize, v: u64) {
        self.data[n].set(v);
        self.has_data[n].set(true);
    }
    /// Always returns 0; events carry no void values.
    pub fn void(&self, _n: usize) -> u64 {
        0
    }
    /// Does nothing; void values cannot be set on an event.
    pub fn set_void(&self, _n: usize, _v: u64) {}
    pub fn has_string(&self) -> bool {
        self.string.borrow().is_some()
    }
    pub fn string(&self) -> Option<String> {
        self.string.borrow().clone()
    }
    pub fn set_string(&self, s: Option<String>) {
        *self.string.borrow_mut() = s;
    }
    /// Always returns false, even after an unknown pointer has been set.
    pub fn has_igz_unknown(&self) -> bool {
        false
    }
    pub fn unknown(&self) -> Option<Rc<dyn Object>> {
        self.unknown.borrow().clone()
    }
    pub fn set_igz_unknown(&self, u: Option<Rc<dyn Object>>) {
        *self.unknown.borrow_mut() = u;
    }
    /// Always returns false; events never carry an extra.
    pub fn has_extra(&self) -> bool {
        false
    }
    /// Returns `None`: an event never has an extra, because `has_extra` is always false and `set_extra` never stores one.
    pub fn extra(&self, _iid: u32) -> Option<DynObj> {
        debug_assert!(!self.has_extra());
        None
    }
    /// Does nothing; an extra is never stored.
    pub fn set_extra(&self, _e: Option<Rc<dyn Object>>) {}
    /// Whether a request for the interface `iid` is answered with the event itself: the standard
    /// sound event interface and the two message interfaces it extends.
    pub fn answers(iid: u32) -> bool {
        iid == ids::IID_IGZSNDEVENTSTD || iid == ids::IID_IGZMESSAGE2STANDARD || iid == ids::IID_IGZMESSAGE2
    }
}

// This event has a single implementation and no separate trait. Its concrete face is keyed by the interface's IID. Events have no class id and are created by the sound system's event factory.
crate::concrete_face!(SndEvent = ids::IID_IGZSNDEVENTSTD);

impl Object for SndEvent {
    // Querying interface ID 1532115876 returns the event's own face. Any other ID is handled by the base message's query, using the base message's interface IDs (0xA52294B4, 1, 0x65297976).
    framework::interfaces! { SndEvent {
        dyn Object,
        id ids::IID_IGZSNDEVENTSTD => |s| s.clone() as framework::DynObj,
        id ids::IID_IGZMESSAGE2STANDARD => |s| s.clone() as framework::DynObj,
        id ids::IID_IGZMESSAGE2 => |s| s.clone() as framework::DynObj,
    } }
}
