//! Reporter that, after a city loads, gathers the plugin pack IDs (property 0x6a871b82) of occupants whose models are missing and shows a dialog listing them.
//! Init runs once: when the message service is set it subscribes to the city-init message, then creates the occupant filter with zoom and rotation 0 and holds a reference to it. The city-init message triggers `do_post_city_init`.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::ViewUtilityStatics;
use av_iface::*;
use framework::libcxx::UnorderedSet;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::missing_plugin_data_reporter::{
    MissingPluginPackOccupantFilter, MissingPluginPacksDialog, PROPERTY_PLUGIN_PACK,
};

/// The message that Init subscribes to and that `do_message` matches on.
pub const MSG_MISSING_PLUGIN_CHECK: u32 = <msg::CityInitC as MessageId>::ID;
/// Interface ID of the message-target interface, which the reporter answers with its message-target subobject.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

pub struct MissingPluginDataReporter {
    pub ref_count: Cell<u32>,
    pub initialized: Cell<bool>,
    pub occupant_filter: RefCell<Option<Rc<MissingPluginPackOccupantFilter>>>,
    me: Weak<MissingPluginDataReporter>,
}

/// The globals `do_post_city_init` reads (view utilities, occupant manager, the popup-modal setting and the packs dialog), gathered so tests can stand in for them. The body uses them the same way.
pub struct PostCityInitEnv<'a> {
    pub view_utilities: Option<&'a dyn ViewUtilityStatics>,
    pub occupant_manager: Option<Rc<dyn OccupantManagerInterface>>,
    pub popup_modal_dialogs_enabled: &'a dyn Fn() -> bool,
    pub do_dialog: &'a dyn Fn(&Rc<MissingPluginPacksDialog>, &UnorderedSet<u32>) -> bool,
}

/// Popup modal dialogs count as enabled only when the app singleton is set and reports them enabled; otherwise false.
fn popup_modal_dialogs_enabled() -> bool {
    av_iface::services::ctx().try_sc4().is_some_and(|app| app.get_popup_dialogs_enabled())
}

/// Shows the missing-plugin packs dialog for the given set of pack IDs and returns its result.
fn do_dialog(dialog: &Rc<MissingPluginPacksDialog>, packs: &UnorderedSet<u32>) -> bool {
    dialog.do_dialog(packs)
}

/// Looks up property `id` on the holder; if it is absent, returns false. Otherwise writes the low byte of the property's uint32 value to `out`. The holder itself is not null-checked.
fn property_value_u32(holder: &dyn PropertyHolderInterface, id: u32) -> Option<u32> {
    let p = holder.get_property(id)?;
    let mut out = 0u32;
    if p.get_property_value().get_val_uint32(&mut out) & 0xff != 0 { Some(out) } else { None }
}

impl MissingPluginDataReporter {
    /// Constructs the reporter with its reference count at 0, not yet initialised, and no occupant filter.
    pub fn new() -> Rc<MissingPluginDataReporter> {
        Rc::new_cyclic(|me| MissingPluginDataReporter {
            ref_count: Cell::new(0),
            initialized: Cell::new(false),
            occupant_filter: RefCell::new(None),
            me: me.clone(),
        })
    }
    /// The message target interface.
    pub fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }
    /// Whether the occupant filter is set.
    pub fn has_occupant_filter(&self) -> bool {
        self.occupant_filter.borrow().is_some()
    }

    /// Initialises the reporter once. When the message service is set, subscribes to the city-init message. Then creates the occupant filter with zoom and rotation 0, holds a reference to it, and marks the reporter initialised. Returns true.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        if let (Some(ms2), Some(t)) = (av_iface::services::ctx().try_ms2(), self.as_target()) {
            ms2.subscribe::<msg::CityInitC>(&t);
        }
        let filter = MissingPluginPackOccupantFilter::new(0, 0);
        *self.occupant_filter.borrow_mut() = Some(filter);
        self.initialized.set(true);
        true
    }

    /// Shuts the reporter down if it was initialised: clears the initialised flag, releases and drops the occupant filter, then unsubscribes from the city-init message when the message service is set. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        drop(self.occupant_filter.borrow_mut().take());
        // From Drop the Weak is dead and there is no TargetRef: the server holds an Rc to its
        // targets, so a reporter being dropped is not in its lists any more. The target is read
        // first, so a drop during the globals' own teardown never touches the dead thread-local.
        if let Some(t) = self.as_target()
            && let Some(ms2) = av_iface::services::ctx().try_ms2()
        {
            ms2.unsubscribe::<msg::CityInitC>(&t);
        }
        true
    }

    /// Runs the post-city-init check against the live globals.
    /// The view utilities global has no null state in this port (it is injected and has no non-panicking accessor), so it is taken as set, as it is after a city's init.
    pub fn do_post_city_init(&self) -> bool {
        let view_utilities = ctx().view_utility_statics();
        let env = PostCityInitEnv {
            view_utilities: Some(&*view_utilities),
            occupant_manager: ctx().try_occupant_manager(),
            popup_modal_dialogs_enabled: &popup_modal_dialogs_enabled,
            do_dialog: &do_dialog,
        };
        self.do_post_city_init_in(&env)
    }

    /// Collects the plugin pack IDs of occupants with missing models into an unordered set of u32 (max load factor 1.0) and shows the dialog for them.
    /// If view utilities is set, copies its zoom and rotation into the occupant filter. Without an occupant manager, returns false.
    /// Otherwise queries the occupant manager for occupants across all cells using the filter. For each occupant, reads property 0x6a871b82 and inserts its value when present, then releases the occupant.
    /// If the set is empty or popup dialogs are disabled, returns true; otherwise returns the dialog's result.
    pub fn do_post_city_init_in(&self, env: &PostCityInitEnv) -> bool {
        let mut packs: UnorderedSet<u32> = UnorderedSet::new();
        let filter = self.occupant_filter.borrow().clone();
        if let Some(view) = env.view_utilities {
            let f = filter.as_ref().expect("+0x20 null: the original writes through it");
            let (mut zoom, mut rotation) = (0i32, 0i32);
            view.get_zoom_and_rotation(&mut zoom, &mut rotation);
            f.zoom.set(zoom);
            f.rotation.set(rotation);
        }
        let Some(om) = env.occupant_manager.as_ref() else {
            return false;
        };
        let mut occupants: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let filter_ref = filter.map(|f| f as Rc<dyn OccupantFilterInterface>);
        om.get_occupants_by_occupant_manager_cells_filter(&mut occupants, None, None, filter_ref.as_ref(), 0xffff_ffff);
        for occ in occupants.drain(..) {
            let holder = occ.as_property_holder().expect("AsPropertyHolder: GetPropertyValue does not test it");
            if let Some(pack) = property_value_u32(&*holder, PROPERTY_PLUGIN_PACK) {
                packs.insert(pack);
            }
            drop(occ);
        }
        if packs.is_empty() {
            return true;
        }
        if !(env.popup_modal_dialogs_enabled)() {
            return true;
        }
        // Creates a fresh packs dialog, shows it, then drops the reference.
        let dialog = MissingPluginPacksDialog::new();
        dialog.add_ref();
        let r = (env.do_dialog)(&dialog, &packs);
        dialog.release();
        r
    }

    /// Answers the message-target interface ID with the reporter's message-target subobject, taking a reference. Any other ID falls through to the base object's query, which answers IID 1 with itself and takes a reference.
    /// The class is not a COM object here: its message-target subobject is the `Rc` itself ([`as_target`](Self::as_target)), so the accepted path answers with the owning `Rc`.
    pub fn query_interface(&self, iid: u32) -> Option<Rc<MissingPluginDataReporter>> {
        if iid == IID_IGZ_MESSAGE_TARGET2 || iid == framework::object::IID_OBJECT {
            self.add_ref();
            return self.me.upgrade();
        }
        None
    }
    /// The MessageTarget2Interface face of the interface lookup (0x452294aa), the `Rc` form.
    pub fn query_rc(&self, iid: u32) -> Option<TargetRef> {
        if iid == IID_IGZ_MESSAGE_TARGET2 {
            return self.as_target();
        }
        None
    }
    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }
    /// Decrements the reference count when it is 2 or more and returns the new count. Otherwise the object is destroyed (the owner's `Rc` drop here) and 0 is returned.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().saturating_sub(1);
        self.ref_count.set(n);
        n
    }
}

impl Drop for MissingPluginDataReporter {
    /// Shuts the reporter down if it was initialised, then tears down the base object.
    fn drop(&mut self) {
        if self.initialized.get() {
            self.shutdown();
        }
    }
}

impl MessageTarget2Interface for MissingPluginDataReporter {
    /// Handles the city-init message: when the message type matches it, runs `do_post_city_init`. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::CityInitC(_) => {
                self.do_post_city_init();
                true
            }
            _ => true,
        })
    }
}

#[cfg(test)]
mod tests_behaviour;
