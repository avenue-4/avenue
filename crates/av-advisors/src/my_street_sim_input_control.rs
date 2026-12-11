//! Embeds the base `ViewInputControl` from av_lib. Virtual calls this type does not override (`SetCursor`, `EndInput`) go to the base.
//! `init_with` takes the sim already as `MyStreetSimInterface`, so the null check and upcast are left to the caller.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;

/// IID of the traffic automaton class. A query for it returns the object whose first interface is the automaton interface.
/// Used by `on_mouse_move`.
pub const IID_C_TRAFFIC_AUTOMATON: u32 = 0x8b99ee7c;
/// The automaton view of a picked occupant that is a traffic automaton, or None for any other occupant.
fn traffic_automaton(o: &Rc<dyn OccupantInterface>) -> Option<Rc<dyn AutomatonInterface>> {
    ::av_automata::traffic_automata::traffic_class_of(o).map(|a| a as Rc<dyn AutomatonInterface>)
}
/// ID assigned to the control by the constructor.
pub const VIEW_INPUT_CONTROL_ID: u32 = 0xcc23d564;
/// Normal cursor, used by `init` and by `on_mouse_move` when no automaton is under the pointer.
pub const CURSOR_DEFAULT: u32 = 0xebf9c962;
/// Cursor shown when the pointer is over an automaton (`on_mouse_move`).
pub const CURSOR_OVER_AUTOMATON: u32 = 0xebf9c971;
/// Virtual-key code for Escape, handled by `on_key_down`.
pub const KEY_ESCAPE: u32 = 27;
/// CheckAutomataFlag(1) exclui o automaton (`OnMouseMove`).
const AUTOMATA_FLAG_EXCLUDED: u32 = 1;
/// Grupos testados, nessa ordem, no ocupante do `PickOccupant` (`OnMouseMove`).
const PICK_GROUPS: [u32; 5] = [0x420b, 0x4201, 0x4215, 0x4001, 0x4200];
/// Group required of the occupants in the box around the terrain (`OnMouseMove`).
const BBOX_GROUP: u32 = 0x4001;

/// MyStreetSimInputControl (sizeof 0x50).
pub struct MyStreetSimInputControl {
    /// The view input control that this input control builds on.
    pub base: ViewInputControl,
    /// The street sim, held as a counted reference.
    pub street_sim: RefCell<Option<Rc<dyn MyStreetSimInterface>>>,
    /// The traffic automaton under the mouse, held as a counted reference.
    pub hover: RefCell<Option<Rc<dyn AutomatonInterface>>>,
    /// The object's own `Rc` once it is one ([`ComSelf`]): what the interface lookup hands out.
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
}

fn addr<T: ?Sized>(p: &Rc<T>) -> *const u8 {
    Rc::as_ptr(p).cast::<u8>()
}

impl Default for MyStreetSimInputControl {
    fn default() -> Self {
        Self::new()
    }
}

impl MyStreetSimInputControl {
    /// Constructor. The base is initialised, the sim and automaton slots are cleared, and the view input control ID is set.
    pub fn new() -> Self {
        let base = ViewInputControl::new();
        base.id.set(VIEW_INPUT_CONTROL_ID);
        Self {
            base,
            street_sim: RefCell::new(None),
            hover: RefCell::new(None),
            me: ::av_lib::occupant_filter::ComSelf::default(),
        }
    }

    /// The control as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Drops the automaton reference, then the sim reference, then the base.
    pub fn drop_d2(&mut self) {
        drop(self.hover.get_mut().take());
        drop(self.street_sim.get_mut().take());
        self.base.drop_d2();
    }

    /// Sets the default cursor, then runs the base's init.
    pub fn init(&self) -> bool {
        ViewInputControlInterface::set_cursor_by_id(&self.base, CURSOR_DEFAULT);
        self.base.init()
    }

    /// Returns false if `init` fails.
    /// Otherwise, if the sim changed, takes a reference to the new sim and releases the old one, then returns true.
    pub fn init_with(&self, sim: Option<&Rc<dyn MyStreetSimInterface>>) -> bool {
        if !self.init() {
            return false;
        }
        let cur = self.street_sim.borrow().as_ref().map(addr);
        if cur == sim.map(addr) {
            return true;
        }
        let old = std::mem::replace(&mut *self.street_sim.borrow_mut(), sim.cloned());
        drop(old);
        true
    }

    /// Releases the sim reference and clears it, runs the base's shutdown, then returns true.
    pub fn shutdown(&self) -> bool {
        let old = self.street_sim.borrow_mut().take();
        drop(old);
        self.base.shutdown();
        true
    }

    /// Never stacks: always returns false.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// Always returns true.
    pub fn on_mouse_exit(&self) -> bool {
        true
    }

    /// Only Escape is handled: it ends input through the base and returns true.
    pub fn on_key_down(&self, vkey: u32, _modifiers: u32) -> bool {
        if vkey != KEY_ESCAPE {
            return false;
        }
        self.base.end_input();
        true
    }

    /// Sets `hover`. If the pointer is the same as the current one, nothing happens. Otherwise the new one gets a
    /// new reference count and the old one is released.
    fn set_hover(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        let cur = self.hover.borrow().as_ref().map(addr);
        if cur == a.map(addr) {
            return;
        }
        let old = std::mem::replace(&mut *self.hover.borrow_mut(), a.cloned());
        drop(old);
    }

    /// Releases the current automaton reference, then picks the occupant under the pointer.
    /// A picked traffic automaton becomes the current automaton if it does not have flag 1 set and is in one of the groups 0x420b, 0x4201, 0x4215, 0x4001 or 0x4200. The groups are checked in that order and the first match wins.
    /// If no automaton was picked, the terrain under the pointer is picked and the box (x-3, y-7, z-3) to (x+3, y+7, z+3) is searched for occupants. The first automaton without flag 1 in group 0x4001 becomes the current automaton. The occupant list is then released.
    /// Cursor is 0xebf9c971 if an automaton is current, otherwise 0xebf9c962. Releases the automaton and the occupant, then returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let mut automaton: Option<Rc<dyn AutomatonInterface>> = None;
        let old = self.hover.borrow_mut().take();
        drop(old);
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
        let occ: Option<Rc<dyn OccupantInterface>> = view.pick_occupant(x, y);
        if let Some(o) = occ.clone() {
            automaton = traffic_automaton(&o);
            if let Some(a) = automaton.clone()
                && !a.check_automata_flag(AUTOMATA_FLAG_EXCLUDED)
                && PICK_GROUPS.iter().any(|&g| o.is_occupant_group(g))
            {
                self.set_hover(Some(&a));
            }
        }
        if automaton.is_none() {
            let mut pos = [0f32; 3];
            if view.pick_terrain(x, y, &mut pos, true) {
                let om = ctx().occupant_manager();
                let min = [pos[0] + -3.0f32, -7.0f32 + pos[1], -3.0f32 + pos[2]];
                let max = [pos[0] + 3.0f32, pos[1] + 7.0f32, pos[2] + 3.0f32];
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                om.get_occupants_by_b_box(&mut list, Some(&min), Some(&max), 0, 0xffff_ffff);
                if !list.is_empty() {
                    for o in &list {
                        drop(automaton.take());
                        automaton = traffic_automaton(o);
                        let Some(a) = automaton.clone() else { continue };
                        if a.check_automata_flag(AUTOMATA_FLAG_EXCLUDED) {
                            continue;
                        }
                        if o.is_occupant_group(BBOX_GROUP) {
                            self.set_hover(Some(&a));
                            break;
                        }
                    }
                }
                om.release_occupant_list(&mut list);
                list.clear();
            }
        }
        let id = if self.hover.borrow().is_none() { CURSOR_DEFAULT } else { CURSOR_OVER_AUTOMATON };
        ViewInputControlInterface::set_cursor_by_id(&self.base, id);
        drop(automaton);
        drop(occ);
        true
    }
}

impl MyStreetSimInputControl {
    /// Returns false unless this control is the view's current input control.
    /// Without an automaton, returns true.
    /// With an automaton, if the occupant has the no-attach property (see `PROPERTY_NO_ATTACH`), returns true and does nothing else. Otherwise attaches the automaton to the sim and returns true.
    pub fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original crashes)");
        let current = view.get_current_view_input_control();
        let me = (&raw const self.base).cast::<u8>();
        if current.as_ref().map(|c| Rc::as_ptr(c).cast::<u8>()) != Some(me) {
            return false;
        }
        let Some(automaton) = self.hover.borrow().clone() else { return true };
        let occ = automaton.as_occupant().expect("AsOccupant: the original does not test");
        let holder = occ.as_property_holder().expect("AsPropertyHolder: the original does not test");
        let mut value = false;
        if prop_bool(&*holder, PROPERTY_NO_ATTACH, &mut value) {
            return true;
        }
        let sim = self.street_sim.borrow().clone().expect("+0x40 cISC4MyStreetSim: the original does not test");
        sim.attach_automaton(self.hover.borrow().as_ref());
        true
    }
}

/// Property that stops `on_mouse_down_l` from attaching the automaton to the sim.
pub const PROPERTY_NO_ATTACH: u32 = 0x1bc4_2c49;

use av_iface::get_property_value as prop_bool;

impl Drop for MyStreetSimInputControl {
    fn drop(&mut self) {
        self.drop_d2();
    }
}

impl Object for MyStreetSimInputControl {
    // Inherited from the base: answers queries for the base unknown interface and the view input control interface.
    framework::interfaces! { MyStreetSimInputControl {
        dyn Object,
        dyn ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // `AddRef` is inherited from the base.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // `Release` is inherited from the base. When the count reaches zero, the final release calls this type's `shutdown`.
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| MyStreetSimInputControl::shutdown(self)))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

/// The vtable of MyStreetSimInputControl (tools/sc4skel.py): the slots the class overrides
/// go to its methods, the rest to the base ViewInputControl.
impl ViewInputControlInterface for MyStreetSimInputControl {
    fn init(&self) -> bool {
        MyStreetSimInputControl::init(self)
    }
    fn shutdown(&self) -> bool {
        MyStreetSimInputControl::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
        ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, window: Option<&Rc<dyn WinInterface>>) {
        ViewInputControlInterface::set_window(&self.base, window);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        MyStreetSimInputControl::should_stack(self)
    }
    fn on_character(&self, character: i8) -> bool {
        ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        MyStreetSimInputControl::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        MyStreetSimInputControl::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        MyStreetSimInputControl::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        MyStreetSimInputControl::on_mouse_exit(self)
    }
    fn activate(&self) {
        ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ViewInputControlInterface::am_capturing(&self.base)
    }
}

#[cfg(test)]
mod tests_pick {
    use super::*;
    use framework::object::RoleLookup;

    /// A picked occupant is kept only when its traffic automaton query succeeds: a car (a vehicle, which is a traffic automaton) is found and refers to the same object as the occupant.
    #[test]
    fn a_picked_car_is_a_traffic_automaton() {
        let car = ::av_automata::automata_leaves::SC4VehicleCom::new();
        let occupant = car.role::<dyn OccupantInterface>().expect("an automaton is an occupant");
        let found = traffic_automaton(&occupant);
        assert!(found.is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&car))));
    }
}
