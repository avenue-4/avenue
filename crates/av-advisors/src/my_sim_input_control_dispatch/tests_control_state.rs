//! State and message behaviour of the My Sim dispatch input control: construction, hover pylon bookkeeping, the control-swap message, pylon removal, shutdown and the interface constants.
use super::*;
use av_testkit::api::FakePylonOccupantInterface;
use av_testkit::{FakeOccupant, Msg};

/// A pylon that records the UI states it is given and keeps its drag state, dispatch state and position.
struct Pylon {
    ui: Cell<u32>,
    ui_log: RefCell<Vec<u32>>,
    drag: Cell<bool>,
    state: Cell<u32>,
    occ: Rc<FakeOccupant>,
}

impl Pylon {
    fn new() -> Rc<Pylon> {
        Rc::new(Pylon {
            ui: Cell::new(1),
            ui_log: RefCell::default(),
            drag: Cell::new(false),
            state: Cell::new(0),
            occ: FakeOccupant::at_cell(0, 0, 0),
        })
    }

    fn dynp(self: &Rc<Self>) -> Rc<dyn PylonOccupantInterface> {
        self.clone()
    }

    /// The address the control compares removal messages against.
    fn addr(&self) -> u64 {
        u64::try_from(Rc::as_ptr(&self.occ.occupant()).cast::<()>().addr()).unwrap()
    }
}

impl Object for Pylon {}

impl FakePylonOccupantInterface for Pylon {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.occ.occupant())
    }
    fn set_ui_state(&self, ui_state: PylonOccupantUIState) {
        self.ui.set(ui_state.0);
        self.ui_log.borrow_mut().push(ui_state.0);
    }
    fn get_ui_state(&self) -> PylonOccupantUIState {
        PylonOccupantUIState(self.ui.get())
    }
    fn get_drag_state(&self) -> bool {
        self.drag.get()
    }
    fn set_drag_state(&self, dragging: bool) {
        self.drag.set(dragging);
    }
    fn set_dispatch_state(&self, dispatch_state: DispatchManagerDispatchState) {
        self.state.set(dispatch_state.0);
    }
    fn get_dispatch_state(&self) -> DispatchManagerDispatchState {
        DispatchManagerDispatchState(self.state.get())
    }
}

fn timer() -> Box<dyn TimerStream> {
    Box::new(crate::my_sim::MySimTimer(av_win::controls::value_support::Timer::new(4)))
}

fn control_with(sim: Option<&Rc<MySim>>) -> Rc<MySimInputControlDispatch> {
    MySimInputControlDispatch::new(sim, timer())
}

fn sim() -> Rc<MySim> {
    MySim::new(crate::my_sim::new_rz_timers())
}

fn addr_of(c: &Rc<MySimInputControlDispatch>) -> u64 {
    u64::try_from(Rc::as_ptr(c).cast::<()>().addr()).unwrap()
}

/// Behaviour: a new control starts idle with its units at 4 and no pylon, filter or drag offset. Why: the original constructor sets the base unit to 4, zeroes the drag fields and the hover pylon, and leaves the control inactive until Init.
#[test]
fn a_new_control_starts_idle() {
    let c = control_with(None);
    assert_eq!(c.value_48.get(), 4);
    assert_eq!(c.can_dispatch.get(), 0);
    assert_eq!((c.drag_offset_x.get(), c.drag_offset_y.get()), (0, 0));
    assert!(!c.active.get());
    assert!(c.hover_pylon.borrow().is_none());
    assert!(c.filter.borrow().is_none());
    assert!(c.my_sim.borrow().is_none());
    assert_eq!(c.drag_start_pos.get(), [0.0; 3]);
    assert_eq!(c.drag_start_state.get(), 0);
    assert!(!c.base.initialized.get());
}

/// Behaviour: the control holds its own reference to the sim it is given. Why: the original constructor calls `AddRef` on the sim, and the destructor releases it.
#[test]
fn a_new_control_holds_a_reference_to_its_sim() {
    let s = sim();
    let before = Rc::strong_count(&s);
    let c = control_with(Some(&s));
    assert_eq!(Rc::strong_count(&s), before + 1);
    drop(c);
    assert_eq!(Rc::strong_count(&s), before);
}

/// Behaviour: the control never stacks with other input controls. Why: the original `ShouldStack` returns 0.
#[test]
fn the_control_never_stacks() {
    assert!(!control_with(None).should_stack());
}

/// Behaviour: shutting down a control that was never initialised does nothing and succeeds. Why: the original returns 1 at once when its initialised flag is clear, before touching the sim.
#[test]
fn shutdown_of_an_uninitialised_control_succeeds_untouched() {
    let c = control_with(None);
    assert!(c.shutdown());
    assert!(!c.active.get());
}

/// Behaviour: the identifiers of the control and its cursor are the two halves of one 64-bit constant. Why: the original stores 0x2BAC4970EBAB04A9 in one write, the control ID in the low half and the cursor in the high half.
#[test]
fn the_control_and_cursor_ids_are_the_halves_of_one_constant() {
    let both: u64 = 3_146_970_988_964_152_489;
    assert_eq!(u64::from(MY_SIM_DISPATCH_CONTROL_ID), both & 0xffff_ffff);
    assert_eq!(u64::from(MY_SIM_DISPATCH_CURSOR_ID), both >> 32);
}

/// Behaviour: the cursor text cleared on shutdown and the pylon identifiers match the game's values. Why: the original passes 1238379597 to the view, filters on interface 0xC9B6D7D6 and occupant type 0xA9B6D7DE.
#[test]
fn the_text_pylon_interface_and_type_constants_match_the_original() {
    assert_eq!(u64::from(DISPATCH_CONTROL_CURSOR_TEXT), 1_238_379_597);
    assert_eq!(IID_PYLON_OCCUPANT, 0xc9b6_d7d6);
    assert_eq!(OCCUPANT_TYPE_PYLON, 0xa9b6_d7de);
}

/// Behaviour: the six notifications are the ones the original subscribes to. Why: Init registers 164149482, 0xE94671EB, 0xE94671EC, 0xE94671ED, 0x894671F6 and 0xAA25827C on the message service.
#[test]
fn the_notification_ids_match_the_original() {
    assert_eq!(<msg::ViewInputControlChanged as MessageId>::ID, 164_149_482);
    assert_eq!(<msg::DispatchBegun as MessageId>::ID, 0xe946_71eb);
    assert_eq!(<msg::DispatchState5 as MessageId>::ID, 0xe946_71ec);
    assert_eq!(<msg::DispatchDeactivated as MessageId>::ID, 0xe946_71ed);
    assert_eq!(<msg::DispatchEnded as MessageId>::ID, 0x8946_71f6);
    assert_eq!(<msg::SimsChanged as MessageId>::ID, 0xaa25_827c);
}

/// Behaviour: the four dispatch notifications are consumed and report handled. Why: the original returns 1 for 0x894671F6 and 0xE94671EB to 0xE94671ED without doing anything else.
#[test]
fn the_four_dispatch_notifications_report_handled() {
    let c = control_with(None);
    for id in [0x8946_71f6u32, 0xe946_71eb, 0xe946_71ec, 0xe946_71ed] {
        assert!(c.do_message(&Msg::new().message(id)), "id {id:#x}");
    }
}

/// Behaviour: a message the control does not know is not handled. Why: the original's switch falls to the default arm and returns 0.
#[test]
fn an_unknown_message_is_not_handled() {
    let c = control_with(None);
    assert!(!c.do_message(&Msg::new().message(0x1234_5678)));
}

/// Behaviour: the sims-changed notification without a sim does nothing and is not handled. Why: the original returns 0 at once when its sim pointer is null.
#[test]
fn sims_changed_without_a_sim_is_not_handled() {
    let c = control_with(None);
    assert!(!c.do_message(&Msg::new().message(0xaa25_827c)));
}

/// Behaviour: the sims-changed notification with an active sim leaves the input controls alone and is not handled. Why: the original only removes all view input controls when the sim reports inactive, and returns 0 either way.
#[test]
fn sims_changed_with_an_active_sim_is_not_handled() {
    let s = sim();
    s.state.set(1);
    let c = control_with(Some(&s));
    assert!(!c.do_message(&Msg::new().message(0xaa25_827c)));
}

/// Behaviour: setting a hover pylon stores it and puts it in UI state 3. Why: the original takes the pylon and sets its UI state to 3 (hover).
#[test]
fn setting_the_hover_pylon_marks_it_hovered() {
    let c = control_with(None);
    let p = Pylon::new();
    c.set_hover_pylon(Some(&p.dynp()));
    assert_eq!(p.ui.get(), 3);
    assert!(c.hover_pylon.borrow().as_ref().is_some_and(|h| std::ptr::addr_eq(Rc::as_ptr(h), Rc::as_ptr(&p))));
}

/// Behaviour: hovering the same pylon again changes nothing. Why: the original returns at once when the pointer is unchanged, so no second UI state is set.
#[test]
fn hovering_the_same_pylon_again_does_nothing() {
    let c = control_with(None);
    let p = Pylon::new();
    c.set_hover_pylon(Some(&p.dynp()));
    c.set_hover_pylon(Some(&p.dynp()));
    assert_eq!(*p.ui_log.borrow(), [3]);
}

/// Behaviour: replacing the hover pylon returns the old one to state 1 and raises the new one to state 3. Why: the original sets the leaving pylon to 1 and releases it before taking the entering pylon at 3.
#[test]
fn replacing_the_hover_pylon_restores_the_old_one() {
    let c = control_with(None);
    let a = Pylon::new();
    let b = Pylon::new();
    c.set_hover_pylon(Some(&a.dynp()));
    c.set_hover_pylon(Some(&b.dynp()));
    assert_eq!(*a.ui_log.borrow(), [3, 1]);
    assert_eq!(*b.ui_log.borrow(), [3]);
    assert!(c.hover_pylon.borrow().as_ref().is_some_and(|h| std::ptr::addr_eq(Rc::as_ptr(h), Rc::as_ptr(&b))));
}

/// Behaviour: clearing the hover pylon puts it back in state 1 and empties the slot. Why: the original sets the leaving pylon to 1 and nulls its pointer when the new one is null.
#[test]
fn clearing_the_hover_pylon_restores_it() {
    let c = control_with(None);
    let p = Pylon::new();
    c.set_hover_pylon(Some(&p.dynp()));
    c.set_hover_pylon(None);
    assert_eq!(p.ui.get(), 1);
    assert!(c.hover_pylon.borrow().is_none());
}

/// Behaviour: clearing an already empty hover changes nothing. Why: the original returns at once when both the stored and the new pointer are null.
#[test]
fn clearing_an_empty_hover_is_a_no_op() {
    let c = control_with(None);
    c.set_hover_pylon(None);
    assert!(c.hover_pylon.borrow().is_none());
}

/// Behaviour: the control-swap message that leaves this control marks it inactive, clears the hover and reports handled. Why: when the old control is this one and the new one is none, the original sets the active byte to 0, calls SetHoverPylon(0) and returns 1.
#[test]
fn leaving_the_control_deactivates_it_and_clears_the_hover() {
    let s = sim();
    let c = control_with(Some(&s));
    c.active.set(true);
    let p = Pylon::new();
    c.set_hover_pylon(Some(&p.dynp()));
    let m = Msg::new().data(1, addr_of(&c)).data(2, 0).message(164_149_482);
    assert!(c.do_message(&m));
    assert!(!c.active.get());
    assert!(c.hover_pylon.borrow().is_none());
    assert_eq!(p.ui.get(), 1);
}

/// Behaviour: leaving the control while the sim's pylon is being dragged puts the pylon back at its drag start. Why: the original copies the saved start position and dispatch state back onto the dragged pylon.
#[test]
fn leaving_mid_drag_restores_the_pylon_position_and_state() {
    let s = sim();
    let drag = Pylon::new();
    *s.pylon.borrow_mut() = Some(drag.dynp());
    drag.drag.set(true);
    drag.state.set(3);
    let c = control_with(Some(&s));
    c.drag_start_pos.set([32.0, 5.0, 48.0]);
    c.drag_start_state.set(1);
    let m = Msg::new().data(1, addr_of(&c)).data(2, 0).message(164_149_482);
    assert!(c.do_message(&m));
    assert_eq!(drag.occ.position.get(), [32.0, 5.0, 48.0]);
    assert_eq!(drag.state.get(), 1);
}

/// Behaviour: leaving the control while the pylon rests leaves the pylon alone. Why: the original only restores position and state when the drag-state byte is set.
#[test]
fn leaving_without_a_drag_leaves_the_pylon_alone() {
    let s = sim();
    let rest = Pylon::new();
    rest.state.set(3);
    *s.pylon.borrow_mut() = Some(rest.dynp());
    let c = control_with(Some(&s));
    c.drag_start_state.set(1);
    let m = Msg::new().data(1, addr_of(&c)).data(2, 0).message(164_149_482);
    assert!(c.do_message(&m));
    assert_eq!(rest.state.get(), 3);
}

/// Behaviour: a swap from this control to itself changes nothing. Why: the original's first branch needs the new control to differ from this one, and the second branch returns 1 whenever the old control is this one.
#[test]
fn swapping_this_control_with_itself_changes_nothing() {
    let c = control_with(None);
    c.active.set(true);
    let a = addr_of(&c);
    assert!(c.do_message(&Msg::new().data(1, a).data(2, a).message(164_149_482)));
    assert!(c.active.get());
}

/// Behaviour: entering the control activates it. Why: when the old control is another one and the new one is this one, the original sets the active byte to 1 and returns 1.
#[test]
fn entering_the_control_activates_it() {
    let c = control_with(None);
    assert!(c.do_message(&Msg::new().data(1, 0x1000).data(2, addr_of(&c)).message(164_149_482)));
    assert!(c.active.get());
}

/// Behaviour: a swap between two other controls leaves this one untouched and reports handled. Why: the original asks the new control for its ID only when the old control is this one, so an unrelated pair is never dereferenced and the message returns 1.
#[test]
fn a_swap_between_other_controls_is_ignored() {
    let c = control_with(None);
    c.active.set(true);
    assert!(c.do_message(&Msg::new().data(1, 0x1000).data(2, 0x2000).message(164_149_482)));
    assert!(c.active.get());
}

/// Behaviour: removal of the hovered pylon's occupant releases the hover. Why: the original compares the removed occupant with the hovered pylon's occupant and nulls the slot on a match.
#[test]
fn removing_the_hovered_occupant_drops_the_hover() {
    let c = control_with(None);
    let p = Pylon::new();
    c.set_hover_pylon(Some(&p.dynp()));
    let m = Msg::new().data(1, p.addr()).message(<msg::OccupantRemoved as MessageId>::ID);
    assert!(c.do_message(&m));
    assert!(c.hover_pylon.borrow().is_none());
}

/// Behaviour: removal of some other occupant keeps the hover and still reports handled. Why: the original returns 1 in both cases and nulls the slot only on an address match.
#[test]
fn removing_another_occupant_keeps_the_hover() {
    let c = control_with(None);
    let p = Pylon::new();
    c.set_hover_pylon(Some(&p.dynp()));
    let m = Msg::new().data(1, p.addr().wrapping_add(8)).message(<msg::OccupantRemoved as MessageId>::ID);
    assert!(c.do_message(&m));
    assert!(c.hover_pylon.borrow().is_some());
}

/// Behaviour: changing to the sim already held keeps it and ends nothing. Why: the original returns 1 at once when the new sim equals the stored one.
#[test]
fn setting_the_current_sim_again_changes_nothing() {
    let s = sim();
    s.put_dispatch_tool_active(true);
    let c = control_with(Some(&s));
    assert!(c.set_new_my_sim(Some(&s)));
    assert!(s.dispatch_tool_active());
}

/// Behaviour: switching to a different sim ends the dispatch tool of the old one and swaps the reference. Why: the original calls `DispatchToolEnd` on the stored sim before storing the new one.
#[test]
fn switching_sims_ends_the_old_sims_tool() {
    let a = sim();
    let b = sim();
    a.put_dispatch_tool_active(true);
    let c = control_with(Some(&a));
    assert!(c.set_new_my_sim(Some(&b)));
    assert!(!a.dispatch_tool_active());
    assert!(c.my_sim.borrow().as_ref().is_some_and(|s| Rc::ptr_eq(s, &b)));
}

/// Behaviour: mouse movement with no 3D view is handled and does nothing. Why: the original returns 1 straight away when the view pointer is null.
#[test]
fn mouse_move_without_a_view_is_handled() {
    let c = control_with(None);
    assert!(c.on_mouse_move(10, 20, 0));
}

/// Behaviour: shutting down an initialised control restores a dragged pylon, ends the tool and clears the drag, the hover and the filter. Why: the original sets the hover pylon back to state 1, restores the dragged pylon from the saved start, calls `DispatchToolEnd`, clears the drag state and releases the filter.
#[test]
fn shutdown_restores_the_dragged_pylon_and_releases_the_filter() {
    let s = sim();
    let drag = Pylon::new();
    drag.drag.set(true);
    drag.state.set(3);
    *s.pylon.borrow_mut() = Some(drag.dynp());
    let c = control_with(Some(&s));
    c.base.initialized.set(true);
    *c.filter.borrow_mut() = Some(MySimPylonFilter::new().into_rc());
    let hover = Pylon::new();
    c.set_hover_pylon(Some(&hover.dynp()));
    c.drag_start_pos.set([16.0, 2.0, 16.0]);
    c.drag_start_state.set(1);
    assert!(c.shutdown());
    assert_eq!(hover.ui.get(), 1);
    assert!(c.hover_pylon.borrow().is_none());
    assert_eq!(drag.occ.position.get(), [16.0, 2.0, 16.0]);
    assert_eq!(drag.state.get(), 1);
    assert!(!drag.drag.get());
    assert!(c.filter.borrow().is_none());
    assert!(!c.base.initialized.get());
}
