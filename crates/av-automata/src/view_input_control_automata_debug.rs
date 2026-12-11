use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::automata::AutomatonClass;
use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::MarkedCellViewInterface;
use av_iface::*;

/// The occupant types accepted, in the order they are compared, are the four type IDs below.
pub const AUTOMATA_OCCUPANT_TYPES: [u32; 4] = [0xc7cc75f1, 0x496e5783, 0x480e6151, 0x897f7ec2];

/// Wraps the base occupant filter and adds no teardown of its own, so it has no `Drop` implementation.
#[derive(Default)]
pub struct AutomataOccupantFilter {
    pub base: OccupantFilter,
}

impl AutomataOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

impl Object for AutomataOccupantFilter {
    // Interface queries are inherited from the base occupant filter and answer Serializable, Object and OccupantFilterInterface.
    // AddRef and Release are the default Object behaviour, not custom logic.
    framework::interfaces! { AutomataOccupantFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl OccupantFilterInterface for AutomataOccupantFilter {
    /// Calls `GetType` on the occupant once per comparison and returns true at the first match.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        for t in AUTOMATA_OCCUPANT_TYPES {
            if occ.get_type() == t {
                return true;
            }
        }
        false
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

impl Serializable for AutomataOccupantFilter {
    framework::delegate! { to self.base;
        fn write(&self, ostream: &dyn OStream) -> bool;
        fn read(&self, istream: &dyn IStream) -> bool;
        fn get_gzclsid(&self) -> u32;
    }
}

/// The base of the 3D view objects. It implements the view object interface and keeps the reference
/// count in `ref_count`.
/// The derived views embed it and forward to it.
#[derive(Default)]
pub struct ViewObject3D {
    /// The reference count.
    pub ref_count: Cell<u32>,
}

impl ViewObject3D {
    /// Interface queries go to the embedded unknown object, which answers only Object and adds a reference to the returned pointer.
    /// `owner` is the view itself, viewed as Object.
    pub fn query_face(&self, owner: Rc<dyn Object>, iid: u32) -> Option<::framework::DynObj> {
        if iid == ::framework::object::IID_OBJECT {
            self.add_ref();
            return Some(framework::answer!(dyn Object, owner));
        }
        None
    }
    /// Delegates to the embedded unknown object's `AddRef`, incrementing its count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }
    /// Delegates to the embedded unknown object's `Release`. A count of 2 or more is decremented. Otherwise the object is deleted (the owner's `Rc` here) and 0 is returned.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        0
    }
    /// Picking is not supported by this view, so this always returns 0.
    pub fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

/// A marked cell view that holds a `MarkedCellView` (a class from the game's app, held through its
/// face since the class is above this crate), plus the automaton it marks. The constructor and the rest
/// of the class are not in this file.
pub struct AutomataMarkedCellView {
    /// The `MarkedCellView` this type wraps.
    pub base: Rc<dyn MarkedCellViewInterface>,
    /// The automaton being viewed.
    pub automaton: RefCell<Option<Rc<dyn AutomatonClass>>>,
    /// An object (only released here).
    pub unknown_80: RefCell<Option<Rc<dyn Object>>>,
    /// A second automaton. Its model is un-highlighted like `automaton`'s.
    pub second_automaton: RefCell<Option<Rc<dyn AutomatonClass>>>,
}

impl AutomataMarkedCellView {
    pub fn new(base: Rc<dyn MarkedCellViewInterface>) -> Self {
        Self {
            base,
            automaton: RefCell::new(None),
            unknown_80: RefCell::new(None),
            second_automaton: RefCell::new(None),
        }
    }

    /// Only acts when `p2` is the automaton currently held (pointer identity; null matches null).
    /// Then, in order: the held model instance, if any, has its highlight turned off; the held automaton is released and cleared.
    /// Then the other held object is released and cleared.
    /// Last, the base marked-cell view's `clear_marked_cells` is called.
    pub fn release_automaton(&self, p2: Option<&Rc<dyn AutomatonClass>>) {
        let same = match (self.automaton.borrow().as_ref(), p2) {
            (None, None) => true,
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            _ => false,
        };
        if !same {
            return;
        }
        // Kept as a real count (observable): T-R8-O1-03 records the automata's counts.
        let f88 = self.second_automaton.borrow().clone();
        if let Some(a) = f88 {
            if let Some(m) = a.get_model_instance() {
                m.set_highlight(0);
            }
            framework::refcount::release(&*a);
            *self.second_automaton.borrow_mut() = None;
        }
        let f78 = self.automaton.borrow().clone();
        if let Some(a) = f78 {
            if let Some(m) = a.get_model_instance() {
                m.set_highlight(0);
            }
            framework::refcount::release(&*a);
            *self.automaton.borrow_mut() = None;
        }
        let f80 = self.unknown_80.borrow().clone();
        if let Some(u) = f80 {
            framework::refcount::release(&*u);
            *self.unknown_80.borrow_mut() = None;
        }
        self.base.clear_marked_cells();
    }
}

/// Only `marked_cell_view` is read in the original binary; the rest of the class (a base view input
/// control in the game's app class) has no symbols here.
pub struct ViewInputControlAutomataDebug {
    /// The automata marked cell view.
    pub marked_cell_view: RefCell<Option<Rc<AutomataMarkedCellView>>>,
}

impl ViewInputControlAutomataDebug {
    /// If a debug view is held, forwards the removed automaton to its `release_automaton`. The match is by identity against the held automaton.
    pub fn automaton_removed_impl(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        let Some(v) = self.marked_cell_view.borrow().clone() else { return };
        let cur = v.automaton.borrow().clone();
        let same = match (cur.as_ref(), a) {
            (Some(x), Some(y)) => std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(y)),
            (None, None) => true,
            _ => false,
        };
        if same {
            v.release_automaton(cur.as_ref());
        } else {
            // Any other automaton: ReleaseAutomaton returns at its first compare.
        }
    }
}

impl crate::automata::AutomataDebugView for ViewInputControlAutomataDebug {
    /// Shutdown hook for the debug view, called by the automata manager's static shutdown.
    /// Never reached: nothing constructs this class, and the debug view is only ever null.
    fn shutdown(&self) {
        unreachable!(
            "cSC4ViewInputControlAutomataDebug No vtable in the binary; spDebugView is only assigned null (SC4Automata.cpp:1138)"
        )
    }
    /// Forwards to `automaton_removed_impl`.
    fn automaton_removed(&self, a: &Rc<dyn AutomatonInterface>) {
        self.automaton_removed_impl(Some(a));
    }
}

/// A frequency marked cell view: a `MarkedCellView` (a class from the game's app, behind its face
/// trait) with a message target at `message_target`, registered on the animation tick manager.
pub struct AutomataFrequencyMarkedCellView {
    pub base: Rc<dyn MarkedCellViewInterface>,
    /// The `MarkedCellView` flag for whether it has been initialized (the face has no getter, so
    /// it is mirrored here).
    pub initialized: Cell<bool>,
    /// The message target the tick manager holds.
    pub message_target: RefCell<Option<framework::message2::TargetRef>>,
}

impl AutomataFrequencyMarkedCellView {
    /// Only runs if the view is initialized. First runs the base marked-cell view's shutdown, then removes this view as a tickable object from the automata manager.
    /// The manager is assumed to exist; there is no null check.
    pub fn shutdown(&self) {
        if !self.initialized.get() {
            return;
        }
        self.base.shutdown();
        self.initialized.set(false);
        let atm = ::av_lib::sl_accessor::atm_typed().expect("SL::ATM() (not null-checked)");
        let atm = atm;
        atm.remove_tickable_object(self.message_target.borrow().as_ref(), 0xc0);
    }
}
