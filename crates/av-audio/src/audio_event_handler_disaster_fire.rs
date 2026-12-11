//! Listens to occupant messages and keeps the "Fires" layer of the audio scape manager in step with the burning fire occupants.
//! Implements the message-target, init/shutdown, occupant-filter, serializable and sound-event-handler interfaces. The sound-event-handler face is not wired yet, and its `do_event` always returns false, so a sound system dispatching to it sees the event as unhandled.
//! No reference count is tracked; the scape manager is released when the handler is dropped.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_api::msg::{self, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use av_iface::*;
use framework::EngineString;
use framework::cast::*;
use framework::init_shutdown::InitShutdown;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

/// Init subscribes, in order, to the occupant inserted and removed messages and the city post-init message.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::OccupantInserted, msg::OccupantRemoved, msg::CityPostInit];
/// Shutdown unsubscribes from the same three messages, in the same order.
pub const UNSUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::CityPostInit, msg::OccupantInserted, msg::OccupantRemoved];
/// The layer id of "Fires" in the scape manager (0x49e4ce85, 1239731845).
pub const FIRE_LAYER: u32 = 0x49e4ce85;
/// The layer's name, "Fires".
pub const FIRE_LAYER_NAME: &str = "Fires";
/// The radius of the "Fires" layer, passed when the layer is created.
pub const FIRE_LAYER_RADIUS: f32 = 100.0;
/// The three layer sounds: (sound id, min, max) for `RegisterLayerSound(FIRE_LAYER`, id, true, 0, min, max).
pub const FIRE_LAYER_SOUNDS: [(u32, i32, i32); 3] =
    [(0x29dc19ef, 1, 9), (0x09dc19a2, 10, 49), (0x09dc1982, 50, 0x7fffffff)];
pub const CLSID_AUDIO_EVENT_HANDLER_DISASTER_FIRE: u32 = 0x69e500bc;

/// AudioEventHandlerDisasterFire.
pub struct AudioEventHandlerDisasterFire {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<Self>,
    pub initialized: Cell<bool>,
    pub scape_manager: RefCell<Option<Rc<dyn AudioScapeManagerInterface>>>,
}

fn occupant_id(occupant: &Rc<dyn OccupantInterface>) -> u32 {
    (Rc::as_ptr(occupant).cast::<()>() as usize).trunc::<u32>()
}

impl AudioEventHandlerDisasterFire {
    /// Starts uninitialized, with a zero count and no scape manager.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), initialized: Cell::new(false), scape_manager: RefCell::new(None) })
    }

    /// Creates the handler and its init/shutdown interface for the COM director.
    pub fn create() -> Rc<Self> {
        Self::new()
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("handler alive") as TargetRef
    }

    /// Always returns false, so the event is reported as not handled.
    pub fn do_event(&self, _event: *mut c_void) -> bool {
        false
    }

    /// Puts the occupant's position into the "Fires" layer with radius 0.
    pub fn iterate_fire_occupant_callback(&self, occupant: Option<&Rc<dyn OccupantInterface>>) {
        let Some(occupant) = occupant else { return };
        let mut p = [0.0f32; 3];
        occupant.get_position(&mut p);
        let sm = self.scape_manager.borrow().clone().expect("null scape manager: the original crashes");
        sm.insert_instance(FIRE_LAYER, occupant_id(occupant), &Vector3 { x: p[0], y: p[1], z: p[2] }, 0.0);
    }

    /// Returns the message's occupant and its position if the occupant is burning, checked through the occupant interface and the fire-occupant inclusion test.
    fn burning(&self, occupant: Option<Rc<dyn OccupantInterface>>) -> Option<(Rc<dyn OccupantInterface>, Vector3)> {
        let occupant = occupant?;
        if !self.is_occupant_included(Some(&occupant)) {
            return None;
        }
        let mut p = [0.0f32; 3];
        occupant.get_position(&mut p);
        Some((occupant, Vector3 { x: p[0], y: p[1], z: p[2] }))
    }
}

impl InitShutdown for AudioEventHandlerDisasterFire {
    /// Runs once. Subscribes to the three messages through the framework's message server, takes the scape manager from the system services, creates the "Fires" layer (radius 100) and registers its three sounds. Any missing piece returns false, and the scape manager is still kept.
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        let Some(ms2) = ctx().try_ms2() else { return false };
        SUBSCRIPTIONS.add(&*ms2, &self.target());
        let sm = crate::services::scape_manager();
        let same = match (&sm, &*self.scape_manager.borrow()) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *self.scape_manager.borrow_mut(), sm);
            drop(old);
        }
        let Some(sm) = self.scape_manager.borrow().clone() else { return false };
        if !sm.create_layer(&EngineString::from(FIRE_LAYER_NAME), FIRE_LAYER, 0, FIRE_LAYER_RADIUS) {
            return false;
        }
        for (id, min, max) in FIRE_LAYER_SOUNDS {
            sm.register_layer_sound(FIRE_LAYER, id, true, 0, min, max);
        }
        self.initialized.set(true);
        true
    }

    /// When initialized, unsubscribes from the city init, inserted and removed messages, releases the scape manager and clears the initialized flag. Always returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        if let Some(ms2) = ctx().try_ms2() {
            UNSUBSCRIPTIONS.remove(&*ms2, &self.target());
        }
        let old = self.scape_manager.borrow_mut().take();
        drop(old);
        self.initialized.set(false);
        true
    }
}

/// The data pointer is the handler. A null occupant or null data returns false. Otherwise the occupant is kept alive for the callback, the callback runs, and true is returned.
pub fn iterate_fire_occupants_on_init_callback(occupant: &Rc<dyn OccupantInterface>, handler_ptr: *mut c_void) -> bool {
    if handler_ptr.is_null() {
        return false;
    }
    // SAFETY: DoMessage passes the handler itself, alive for the whole IterateOccupants.
    let handler = unsafe { &*(handler_ptr as *const AudioEventHandlerDisasterFire) };
    let keep = handler.me.upgrade();
    handler.iterate_fire_occupant_callback(Some(occupant));
    drop(keep);
    true
}

impl MessageTarget2Interface for AudioEventHandlerDisasterFire {
    /// Handles the occupant inserted and removed messages for included occupants: removes the occupant from, or inserts its position into, the "Fires" layer. On city init, iterates over every occupant using this handler as the filter. Always returns true.
    fn do_message(&self, message: &MessageRef) -> bool {
        match_msg!(message {
            msg::OccupantRemoved(m) => {
                if let Some((occupant, _)) = self.burning(m.occupant) {
                    let sm = self.scape_manager.borrow().clone();
                    sm.expect("null scape manager: the original crashes").remove_instance(FIRE_LAYER, occupant_id(&occupant));
                }
            }
            msg::OccupantInserted(m) => {
                if let Some((occupant, pos)) = self.burning(m.occupant) {
                    let sm = self.scape_manager.borrow().clone();
                    sm.expect("null scape manager: the original crashes").insert_instance(FIRE_LAYER, occupant_id(&occupant), &pos, 0.0);
                }
            }
            msg::CityPostInit(_) => {
                let om = ctx().occupant_manager();
                let me = self.me.upgrade().expect("handler alive");
                let filter = me.clone() as Rc<dyn OccupantFilterInterface>;
                om.iterate_occupants_filter(
                    iterate_fire_occupants_on_init_callback,
                    Rc::as_ptr(&me) as *mut c_void,
                    None,
                    None,
                    Some(&filter),
                );
            }
            _ => {}
        });
        true
    }
}

impl Object for AudioEventHandlerDisasterFire {
    // Answers queries for the init/shutdown, sound-event-handler, unknown and message-target interfaces, adding a reference to each. Does not answer the occupant-filter interface. See the module docs for the sound-event-handler seam.
    framework::interfaces! { AudioEventHandlerDisasterFire {
        dyn InitShutdown,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl OccupantFilterInterface for AudioEventHandlerDisasterFire {
    /// Null gives false. Otherwise returns true if the occupant is a fire occupant, checked by querying for the fire-occupant interface, which is released immediately.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occupant) = occupant else { return false };
        occupant.as_fire_occupant().is_some()
    }
    /// Always returns true: every occupant type is included.
    fn is_occupant_type_included(&self, _occupant_type: u32) -> bool {
        true
    }
    /// Always returns true: every property holder is included.
    fn is_property_holder_included(&self, _holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

// Releases the scape manager when one is held.
