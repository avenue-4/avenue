//! Sign/label filter and the demolish input control for signs and labels.
//! The filter is an occupant filter (base and macro in `view_input_control_query.rs`).
//! The control's slots are inherent methods. `set_selection` returns nothing.
//! Pending: the mouse-up sound, as the sound system has no trait yet.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;

use crate::view_input_control_demolish::PROP_TYPE_SIGNPOST;
use crate::view_input_control_query::{OCCUPANT_TYPE_PROP, OccupantFilter, occ_ref};

/// Prop type of a label.
pub const PROP_TYPE_LABEL: u32 = 0xcb79919b;
/// ID of the control and of the cursor, written during init.
pub const SIGN_LABEL_DEMOLISH_ID: u32 = 0xcbcc987e;
pub const SIGN_LABEL_DEMOLISH_CURSOR_ID: u32 = 0x8bd4b428;

/// SignOrLabelFilter (sizeof 0x18).
#[derive(Default)]
pub struct SignOrLabelFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(SignOrLabelFilter, base, into_rc);

// The filter has no teardown work; dropping it does nothing extra.

impl OccupantFilterInterface for SignOrLabelFilter {
    /// Accepts an occupant only if it is a sign or label prop.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        if occ.get_type() != OCCUPANT_TYPE_PROP {
            return false;
        }
        let Some(p) = occ.as_prop_occupant() else {
            return false;
        };
        let t = p.get_prop_type();
        t == PROP_TYPE_SIGNPOST || t == PROP_TYPE_LABEL
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// Plays the demolish sound effect through the sound system.
fn play_demolish_sound(ss: &Rc<dyn sl::SndSysInterface>) {
    let s = ss;
    s.post_event_data(0xea45_1903, 0x8a5e_c047, 0, 0, 0);
}

/// ViewInputControlSignLabelDemolish.
#[derive(Default)]
pub struct ViewInputControlSignLabelDemolish {
    pub base: ViewInputControl,
    /// The label or sign filter (set in `init`).
    pub filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// The sign or label under the mouse, with a reference held.
    pub selection: RefCell<Option<Rc<dyn PropOccupantInterface>>>,
}

fn same_prop(a: Option<&Rc<dyn PropOccupantInterface>>, b: Option<&Rc<dyn PropOccupantInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>(),
        _ => false,
    }
}

impl ViewInputControlSignLabelDemolish {
    /// Builds the control with the base initialised and the filter and selection fields zeroed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Dropping releases the two held fields and then the base.
    pub fn drop_d1(&mut self) {
        self.selection.borrow_mut().take();
        self.filter.borrow_mut().take();
    }

    /// Initialises the control: sets the ID and cursor, and creates a new sign/label filter (releasing any previous one).
    /// Turns on showing signs and labels on the developer property manager, then runs the base's init.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(SIGN_LABEL_DEMOLISH_ID);
        self.base.cursor_id.set(SIGN_LABEL_DEMOLISH_CURSOR_ID);
        let f: Rc<dyn OccupantFilterInterface> = SignOrLabelFilter::default().into_rc();
        let old = self.filter.borrow_mut().replace(f);
        drop(old);
        ctx().prop_developer().show_signs_and_labels(true);
        self.base.init();
        true
    }

    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let old = self.filter.borrow_mut().take();
        drop(old);
        self.base.shutdown();
        true
    }

    /// Removes the current selection from the property manager, releases it, and plays the demolish sound.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        let Some(sel) = self.selection.borrow().clone() else { return true };
        ctx().prop_manager().remove_prop_a(sel.as_occupant().as_ref());
        drop(sel);
        self.selection.borrow_mut().take();
        if let Some(ss) = ctx().try_ss() {
            play_demolish_sound(&ss);
        }
        true
    }

    /// Highlight of a sign or label: a label is set with `set_alpha(alpha)`, a sign with
    /// `set_dynamic(dynamic)`.
    /// `get_prop_type` is called again in the second test.
    fn highlight(p: &dyn PropOccupantInterface, alpha: f32, dynamic: bool) {
        if p.get_prop_type() == PROP_TYPE_LABEL {
            if let Some(d) = p.as_occupant().and_then(|o| o.as_text_decal_occupant()) {
                d.set_alpha(alpha);
            }
        } else if p.get_prop_type() == PROP_TYPE_SIGNPOST
            && let Some(s) = p.as_occupant().and_then(|o| o.as_signpost_occupant())
        {
            s.set_dynamic(dynamic);
        }
    }

    /// Sets the old selection back to 0.5 and static, and the new one to 0.7 and dynamic.
    pub fn set_selection(&self, p: Option<Rc<dyn PropOccupantInterface>>) {
        let old = self.selection.borrow().clone();
        if let Some(o) = &old {
            Self::highlight(&**o, 0.5, false);
        }
        if !same_prop(old.as_ref(), p.as_ref()) {
            *self.selection.borrow_mut() = p;
        }
        drop(old);
        let cur = self.selection.borrow().clone();
        if let Some(c) = cur {
            Self::highlight(&*c, 0.7, true);
        }
    }

    /// Picks the sign or label under the cursor. First tries the renderer's pick with the filter; on a hit, takes the model's owner (borrowed, not addref'd) and queries it as a prop occupant, then releases the model.
    /// Without a prop hit, falls back to picking the terrain position (water excluded, always succeeds) and taking the first occupant at that position that matches the filter; that occupant is also queried as a prop occupant.
    /// Neither the renderer nor the occupant manager result is checked for null, and neither is the model's owner. Returns an owned Rc rather than a raw pointer.
    pub fn pick_sign_or_label(&self, x: i32, y: i32) -> Option<Rc<dyn PropOccupantInterface>> {
        let mut prop: Option<Rc<dyn PropOccupantInterface>> = None;
        let filter = self.filter.borrow().clone();
        let r = ctx().renderer();
        let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
        if r.pick(x, y, filter.as_ref(), &mut model) {
            let m = model.take().expect("Pick true writes the model");
            let owner = m.get_owner().expect("GetOwner (the original does not test)");
            prop = handle_occupant(&owner).and_then(|o| o.as_prop_occupant());
            drop(owner);
            drop(m);
            if prop.is_some() {
                return prop;
            }
        }
        let mut pos = [0.0f32; 3];
        if r.pick_terrain_screen(x, y, &mut pos, false, true) {
            let mut occ: Option<Rc<dyn OccupantInterface>> = None;
            ctx().occupant_manager().get_first_occupant_by_position_filter(&mut occ, pos[0], pos[2], filter.as_ref());
            if let Some(o) = occ {
                prop = o.as_prop_occupant();
            }
        }
        prop
    }

    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        let p = self.pick_sign_or_label(x, y);
        self.set_selection(p);
        true
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlSignLabelDemolish {
    crate::com_macros::view_input_control_faces!(ViewInputControlSignLabelDemolish);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.base.final_release_with(|| ::av_iface::ViewInputControlInterface::shutdown(self))
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlSignLabelDemolish);

/// ViewInputControlInterface of `ViewInputControlSignLabelDemolish`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlSignLabelDemolish {
    fn init(&self) -> bool {
        ViewInputControlSignLabelDemolish::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlSignLabelDemolish::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, win: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, ch: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_down(&self.base, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlSignLabelDemolish::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlSignLabelDemolish::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_exit(&self.base)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}
