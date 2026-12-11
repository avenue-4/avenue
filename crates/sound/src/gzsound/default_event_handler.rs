//! The default event handler registered with the sound system on start.
//! Event ids; Data1..Data3 of the event are its arguments:
//! - 1: GetSound(Data1) then Play(1024, false, 1); returns true when played.
//! - 2: Stop, 4: Kill, 3: nothing.
//! - property cache bridge (always returns false so later handlers also see the event): -365603833 SetInstanceProperty(d1, d2, d3), 171267095 RemoveGlobalProperty(d1), -902474794 AddInstance(d1), 171267084 RemoveInstanceProperty(d1, d2), -902474777 RemoveInstance(d1), 171267089 SetGlobalProperty(d1, d2).
//!   The sound manager and sound system are taken in the constructor.

use std::rc::Rc;

use crate::com::{self, Object};
use crate::gzsound::event::SndEvent;
use crate::gzsound::mgr::SndMgrImpl;
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::SndEventHandler;
use crate::interfaces::SndInterface;

// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const EVENT_SET_INSTANCE_PROPERTY: u32 = -365603833i32 as u32;
pub const EVENT_REMOVE_GLOBAL_PROPERTY: u32 = 171267095;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const EVENT_ADD_INSTANCE: u32 = -902474794i32 as u32;
pub const EVENT_REMOVE_INSTANCE_PROPERTY: u32 = 171267084;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const EVENT_REMOVE_INSTANCE: u32 = -902474777i32 as u32;
pub const EVENT_SET_GLOBAL_PROPERTY: u32 = 171267089;

pub struct SndDefaultEventHandler {
    /// f10
    mgr: Option<Rc<SndMgrImpl>>,
    /// f18
    sys: Option<Rc<SndSys>>,
}

impl SndDefaultEventHandler {
    /// Creates a new default event handler.
    pub fn new() -> Rc<Self> {
        let sys = com::snd_sys();
        let mgr = com::snd_mgr();
        Rc::new(SndDefaultEventHandler { mgr, sys })
    }

    fn get_snd(&self, id: u32) -> Option<Rc<dyn SndInterface>> {
        self.mgr.as_ref()?.get_snd(id, 0, None)
    }
}

impl Object for SndDefaultEventHandler {
    framework::interfaces! { SndDefaultEventHandler {
        dyn Object,
        dyn SndEventHandler,
    } }
}

impl SndEventHandler for SndDefaultEventHandler {
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        let cache = || self.sys.as_ref().and_then(|s| s.get_snd_property_cache());
        match evt.event_id() {
            ids::EVENT_PLAY => {
                let id = evt.data_u32(0);
                if id == 0 {
                    return false;
                }
                match self.get_snd(id) {
                    Some(s) => {
                        s.play(1024, false, 1);
                        true
                    }
                    None => false,
                }
            }
            EVENT_SET_INSTANCE_PROPERTY => {
                if let Some(c) = cache() {
                    c.set_instance_property_u32(evt.data_u32(0), evt.data_u32(1), evt.data_u32(2));
                }
                false
            }
            EVENT_REMOVE_GLOBAL_PROPERTY => {
                if let Some(c) = cache() {
                    c.remove_global_property(evt.data_u32(0));
                }
                false
            }
            ids::EVENT_NOP => false,
            EVENT_ADD_INSTANCE => {
                if let Some(c) = cache() {
                    c.add_instance(evt.data_u32(0));
                }
                false
            }
            ids::EVENT_KILL => {
                let id = evt.data_u32(0);
                if id != 0
                    && let Some(s) = self.get_snd(id)
                {
                    s.kill();
                }
                false
            }
            ids::EVENT_STOP => {
                let id = evt.data_u32(0);
                if id != 0
                    && let Some(s) = self.get_snd(id)
                {
                    s.stop();
                }
                false
            }
            EVENT_REMOVE_INSTANCE_PROPERTY => {
                if let Some(c) = cache() {
                    c.remove_instance_property(evt.data_u32(0), evt.data_u32(1));
                }
                false
            }
            EVENT_REMOVE_INSTANCE => {
                if let Some(c) = cache() {
                    c.remove_instance(evt.data_u32(0));
                }
                false
            }
            EVENT_SET_GLOBAL_PROPERTY => {
                if let Some(c) = cache() {
                    c.set_global_property_u32(evt.data_u32(0), evt.data_u32(1));
                }
                false
            }
            // The explicit `EVENT_NOP` arm documents that the no-op event is known; unknown events answer the same.
            #[allow(clippy::match_same_arms)]
            _ => false,
        }
    }
}
