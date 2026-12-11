//! Filter that keeps only occupants whose models are missing, scoped to a zoom level and rotation.
//! Dialog listing the missing plugin packs. It is the message filter for that window and carries a reference count.

use av_iface::prelude::ctx;
use std::cell::Cell;
use std::rc::{Rc, Weak};

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;
use av_win::message::Message;
use av_win::win::{WinMessageFilter, WinRef};
use framework::cast::*;
use framework::libcxx::UnorderedSet;

use ::av_render::model_maker_utils::{get_all_model_instance_ids, get_occupant_orientation_and_state};

/// Property that marks an occupant as coming from a plugin pack.
pub const PROPERTY_PLUGIN_PACK: u32 = 0x6a87_1b82;
/// Property whose presence is the bool returned by `GetAllModelInstanceIDs`.
pub const PROPERTY_MODEL_FLAG: u32 = 0xe83a_081d;
/// IID of the model resource requested from the resource manager.
pub const IID_MODEL_RESOURCE: u32 = 0x456b_8f1d;

/// MissingPluginPackOccupantFilter (sizeof 0x20).
pub struct MissingPluginPackOccupantFilter {
    pub base: OccupantFilter,
    pub zoom: Cell<i32>,
    pub rotation: Cell<i32>,
}

impl MissingPluginPackOccupantFilter {
    /// Constructs the filter for the given zoom level and rotation.
    pub fn new(zoom: i32, rotation: i32) -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new(), zoom: Cell::new(zoom), rotation: Cell::new(rotation) })
    }

    /// Gets all model instance IDs into a vector of four, with type and group 0. The first non-zero ID decides: the resource `{type, group, id}` is loaded from the resource manager, returning 0 if it loads and 1 if it does not. With no non-zero ID, returns 2.
    pub fn are_models_available_for_zoom_and_rotation(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        instance_kind: u32,
        variant: i32,
        is_flipped: bool,
    ) -> i32 {
        let mut ids = vec![0u32; 4];
        let (mut type_id, mut group_id) = (0u32, 0u32);
        get_all_model_instance_ids(
            &mut ids,
            None,
            occ,
            zoom,
            rotation,
            variant,
            is_flipped,
            instance_kind,
            &mut type_id,
            &mut group_id,
        );
        for &id in &ids {
            if id != 0 {
                return i32::from(!rm_get_resource(type_id, group_id, id, IID_MODEL_RESOURCE));
            }
        }
        2
    }

    /// Checks the property holder for the model-flag property and reads the occupant's orientation and state, then uses the filter's zoom and rotation. If that result is 2, it tries zoom levels 4 down to 0 (skipping the filter's stored zoom) with rotation 0, stopping at the first result that is not 2.
    pub fn are_models_available(&self, occ: &Rc<dyn OccupantInterface>) -> i32 {
        let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not test it)");
        let (mut a5, mut a6) = (0u32, 0i32);
        let flag = holder.has_property(PROPERTY_MODEL_FLAG);
        get_occupant_orientation_and_state(&**occ, &mut a5, &mut a6);
        let r =
            self.are_models_available_for_zoom_and_rotation(occ, self.zoom.get(), self.rotation.get(), a5, a6, flag);
        if r != 2 {
            return r;
        }
        for z in (0..=4).rev() {
            if z != self.zoom.get() {
                let r = self.are_models_available_for_zoom_and_rotation(occ, z, 0, a5, a6, flag);
                if r != 2 {
                    return r;
                }
            }
        }
        2
    }
}

/// Asks the resource manager for the resource and immediately releases what it returns (the `Box` is dropped here).
fn rm_get_resource(type_id: u32, group_id: u32, instance: u32, iid: u32) -> bool {
    let key = PersistResourceKey { type_id, group_id, instance_id: instance };
    let rm = ctx().rm();
    let mut out = None;
    rm.get_resource(&key, iid, &mut out, 0, None)
}

// Destructor with no extra cleanup beyond the base; the owning `Rc` releases the memory.

::av_lib::occupant_filter_com!(MissingPluginPackOccupantFilter, base);

impl OccupantFilterInterface for MissingPluginPackOccupantFilter {
    /// Checks the property holder for the plugin-pack property (no null checks), then requires `are_models_available` to return 1.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not test it)");
        if !holder.has_property(PROPERTY_PLUGIN_PACK) {
            return false;
        }
        self.are_models_available(occ) == 1
    }
    /// Accepts every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

/// IID of the window message filter interface.
pub const IID_IGZ_WIN_MESSAGE_FILTER: u32 = 0xc6ae_7085;
/// The dialog window's ID (`CreateWindowFromScript(.., 0x2a5cfb2c)`, tested by `DoMessage`).
pub const DIALOG_WIN_ID: u32 = 0x2a5c_fb2c;
/// The button message the dialog handles: type 3, 0x287259f6.
pub const DIALOG_MSG_ID: u32 = 0x2872_59f6;
/// Group of the dialog's script layout (type 0, instance 0xea89b6c3).
pub const DIALOG_SCRIPT_GROUP: u32 = 0x96a0_06b0;
pub const DIALOG_SCRIPT_INSTANCE: u32 = 0xea89_b6c3;
/// The list box child (GetChildAs(0x6a89fb3a, WinListBoxInterface) in `DoDialog`).
pub const DIALOG_LIST_BOX_ID: u32 = 0x6a89_fb3a;
/// The LTEXT of the line's label: cSLString(0x6a231eaa, 0x6a89c0d9, true) in `DoDialog`.
pub const DIALOG_LABEL_GROUP: u32 = 0x6a23_1eaa;
pub const DIALOG_LABEL_INSTANCE: u32 = 0x6a89_c0d9;
/// The button that ends the dialog (0xaa89faf5; the result of showing the dialog is compared with
/// it).
pub const DIALOG_OK_BUTTON: u32 = 0xaa89_faf5;

/// MissingPluginPacksDialog (sizeof 0x10).
pub struct MissingPluginPacksDialog {
    pub ref_count: Cell<u32>,
    me: Weak<Self>,
}

impl MissingPluginPacksDialog {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { ref_count: Cell::new(0), me: me.clone() })
    }

    /// Shows the dialog modally under the app window, with one "%s %d" line per missing pack in the list box. Returns true if the user ends it with the confirm button (0xaa89faf5).
    /// Returns false if there is no app window or no window to show. Otherwise it registers this as a message filter and clears the window's message procedure. For each pack in the set's order, the list box gets a line formatted as "%s %d" from the localized label and the pack ID, appended at the end. It then restores the saved window location, runs the modal loop, saves the location again, and destroys the window.
    pub fn do_dialog(self: &Rc<Self>, packs: &UnorderedSet<u32>) -> bool {
        use av_win::controls::r#gen::as_win_gen;
        use av_win::controls::list_box::{WinListBoxInterface, as_list_box};
        use framework::string::{EngineString, SprintfArg};
        let Some(parent) = av_iface::services::ctx().try_win_sc4_app_win() else { return false };
        let key = av_iface::iface::ResourceKey {
            type_id: 0,
            group_id: DIALOG_SCRIPT_GROUP,
            instance_id: DIALOG_SCRIPT_INSTANCE,
        };
        let Some(w) = crate::app_statics::create_window_from_script_key(&key, &parent, DIALOG_WIN_ID) else {
            return false;
        };
        w.add_message_filter(self.clone() as Rc<dyn WinMessageFilter>);
        if let Some(g) = as_win_gen(&*w) {
            g.set_win_proc(None);
        }
        let list = w.get_child_as(DIALOG_LIST_BOX_ID, av_win::ids::IID_IGZWINLISTBOX);
        if let Some(lw) = &list {
            let label = ::av_lib::sl_string::SLString::from_ids(DIALOG_LABEL_GROUP, DIALOG_LABEL_INSTANCE, true);
            let mut line = EngineString::new();
            for &pack in packs.iter() {
                line.sprintf(
                    b"%s %d",
                    &[SprintfArg::Str(label.string.as_str().as_bytes()), SprintfArg::Int(u64::from(pack))],
                );
                if let Some(lb) = as_list_box(&**lw) {
                    lb.insert_string(line.as_str(), -2, 0);
                }
            }
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&w), true);
        let r = wm.do_modal_win(&w);
        saver.save_window_location(Some(&w));
        let ok = r as u32 == DIALOG_OK_BUTTON;
        wm.destroy_window(&w);
        ok
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count and returns the new count while it is at least 2. Otherwise it frees the object (the owning `Rc` here) and returns 0.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        0
    }

    /// Answers the window message filter interface (adding a reference) for its IID; any other IID gets `None`.
    /// This is not a COM object in the port, since the message filter is a plain trait, so the accepted path returns the owning `Rc`.
    pub fn query_interface(&self, iid: u32) -> Option<Rc<MissingPluginPacksDialog>> {
        match iid {
            IID_IGZ_WIN_MESSAGE_FILTER | 1 => {
                self.add_ref();
                self.me.upgrade()
            }
            _ => None,
        }
    }

    /// The `Rc` form of the interface lookup.
    pub fn query_rc(&self, iid: u32) -> Option<Rc<dyn WinMessageFilter>> {
        match iid {
            IID_IGZ_WIN_MESSAGE_FILTER | 1 => Some(self.me.upgrade()? as Rc<dyn WinMessageFilter>),
            _ => None,
        }
    }
}

/// Checks that the window ID matches, the message type is 3, and the message's 32-bit data word equals 0x287259f6.
pub fn is_dialog_button_message(win_id: u32, msg: &Message) -> bool {
    win_id == DIALOG_WIN_ID && msg.msg_type == 3 && msg.p1.trunc::<u32>() == DIALOG_MSG_ID
}

impl WinMessageFilter for MissingPluginPacksDialog {
    /// Handles dialog messages. Gets the window's ID (no null check) and tests it with [`is_dialog_button_message`]. Returns true when the message matches; if the message's 32-bit payload is the confirm button 0xaa89faf5, it first calls the window manager's handler with (15, win, button).
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        let w = win.expect("cIGZWin* (the original calls GetID without a test)");
        if !is_dialog_button_message(w.get_id(), msg) {
            return false;
        }
        if msg.p2.trunc::<u32>() != DIALOG_OK_BUTTON {
            return true;
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.win_msg_post(15, av_win::win::handle_of(Some(w)), msg.p2);
        true
    }
}

#[cfg(test)]
mod tests_behaviour;
