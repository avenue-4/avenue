//! The attractor places an invisible dummy occupant at the effect's position and attaches automata controllers to it: either one controller built from a template name, or the controllers of an occupant group.
//! Memory is owned by `Rc`: cloning and dropping take over the add-ref and release of the occupant and controllers. The reference counters of the description and effect are kept in step with add and release.
//! A missing city, a missing automata controller manager where it is not checked, or a missing description panics.
//! `read` always returns true, since the stream's bool read is truthy. The string read goes through a static `EngineString` that keeps the last string read. A failed read leaves it unchanged, so it is kept as `IN_STRING`.

use ::av_lib::occupant::{CLSID_OCCUPANT, Occupant};
use av_api::prelude::ctx;
use av_iface::*;
use framework::Object;
use framework::string::EngineString;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::camera_effect::{ref_add, ref_release};
use crate::thread_state::THREAD_STATE;

/// The attractor description. Its reference count is kept in `ref_count`.
pub struct AttractorDescription {
    /// Self handle: Instantiate (`&self`) hands the description to the new effect.
    me: Weak<AttractorDescription>,
    /// The reference count.
    pub ref_count: Cell<u32>,
    /// A string holding the controller template name, or the occupant group name.
    pub name: RefCell<String>,
    /// A bool: the name is an occupant group.
    pub is_occupant_group: Cell<bool>,
}

impl AttractorDescription {
    /// Creates a description with a zero reference count, an empty name, and not marked as an occupant group.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| AttractorDescription {
            me: me.clone(),
            ref_count: Cell::new(0),
            name: RefCell::new(String::new()),
            is_occupant_group: Cell::new(false),
        })
    }

    /// `name.c_str()` seen as C: up to the first NUL.
    fn name_c(&self) -> String {
        let s = self.name.borrow();
        match s.find('\0') {
            Some(i) => s[..i].to_owned(),
            None => s.clone(),
        }
    }
}

/// Frees the name string, then drops the reference counter.
impl Drop for AttractorDescription {
    fn drop(&mut self) {}
}

impl ComponentDescription for AttractorDescription {
    /// Type identifier for this effect kind: 4.
    fn type_(&self) -> i32 {
        0x4
    }

    /// Creates a new attractor effect bound to this description.
    fn instantiate(&self) -> Option<Rc<dyn ComponentEffect>> {
        let me = self.me.upgrade()?;
        Some(Rc::new(AttractorEffect::new(Some(&me))))
    }

    /// Reads the description: a 16-bit value is read and discarded, then the name string is read into a static buffer and copied into the name. The occupant-group flag is read as a byte, where non-zero means true.
    fn read(&self, stream: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        stream.get_uint16(&mut version);
        let s = THREAD_STATE.with(|tls| {
            let st = &tls.attractor_effect_in_string;
            let mut st = st.borrow_mut();
            stream.get_gz_str(&mut st);
            st.as_str().to_owned()
        });
        *self.name.borrow_mut() = s;
        let mut b: u8 = 0;
        stream.get_uint8(&mut b);
        self.is_occupant_group.set(b != 0);
        true
    }

    /// Writes the description: a 16-bit zero, the name as a string, then the occupant-group flag as a byte. Returns true.
    fn write(&self, stream: &dyn OStream) -> bool {
        stream.set_uint16(0);
        let c = std::ffi::CString::new(self.name_c()).expect("no NUL after name_c");
        stream.set_rz_char_str(&c);
        stream.set_uint8(u8::from(self.is_occupant_group.get()));
        true
    }

    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        ref_add(&self.ref_count)
    }

    /// Decrements the reference count.
    fn release(&self) -> u32 {
        ref_release(&self.ref_count)
    }
}

/// DummyOccupant (sizeof 0x70): an Occupant with a position and a point bounding box.
pub struct DummyOccupant {
    pub occ: Occupant,
    /// The occupant's `&self` init and shutdown post a message that hands this object to the message server, so the `me` weak handle is needed. The `com_class` form answers that query through it.
    me: Weak<DummyOccupant>,
    /// The position.
    pub pos: Cell<[f32; 3]>,
}

impl DummyOccupant {
    /// Creates a dummy occupant with its position zeroed and its base occupant state constructed.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| DummyOccupant { occ: Occupant::new(), me: me.clone(), pos: Cell::new([0.0; 3]) })
    }
    fn occ_init(&self) -> bool {
        self.occ.init(self)
    }
    fn occ_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    /// Writes the occupant's position into the output.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        *p = self.pos.get();
    }
    /// Sets the occupant's position.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.pos.set(*p);
    }
    /// The bounding box is degenerate: both corners are the position.
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        let p = self.pos.get();
        *a = p;
        *b = p;
    }
}

/// Drops the base occupant state.
impl Drop for DummyOccupant {
    fn drop(&mut self) {}
}

impl Object for DummyOccupant {
    // Has no interface query of its own. The base occupant's and its property holder's are used, in that order. Uses the legacy form with `me` rather than `T: Rc`, because the base occupant's `&self` message posting queries it.
    framework::interfaces! { DummyOccupant {
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn ExemplarPropertyHolderInterface>,
        dyn PropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn PropertyHolderInterface>,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The count stays Occupant's, whose last Release runs FinalRelease (as the pilot occupants keep it).
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for DummyOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.occ.write(self, s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.occ.read(s)
    }
    framework::gzclsid! {
        /// Returns the occupant class identifier.
        return CLSID_OCCUPANT
    }
}

::av_lib::sc4_occupant_impl!(DummyOccupant, occ, self_handle me);

/// The attractor effect. Its reference count is kept in `ref_count`.
pub struct AttractorEffect {
    /// The reference count.
    pub ref_count: Cell<u32>,
    /// The description. Its reference count is increased in the constructor and decreased in the
    /// destructor.
    pub desc: Option<Rc<AttractorDescription>>,
    /// The position (set when the transforms are set).
    pub pos: Cell<[f32; 3]>,
    /// Whether the effect has been started.
    pub started: Cell<bool>,
    /// A float: time since start. `ApplyEffect` adds to it.
    pub elapsed: Cell<f32>,
    /// The dummy occupant.
    pub dummy_occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The controller made from the template name.
    pub controller: RefCell<Option<Rc<dyn AutomataControllerInterface>>>,
}

/// Calls `get_automata_controller_manager()` on the city. The city is not tested.
fn automata_controller_manager() -> Option<Rc<dyn AutomataControllerManagerInterface>> {
    let city = ctx().try_city().expect("cSC4AttractorEffect: SL::spCity is null (null dereference in the original)");
    city.get_automata_controller_manager()
}

impl AttractorEffect {
    /// Creates an effect bound to the description (if any), taking a reference to it. The counter starts at zero, the internal state is cleared, and no occupant or controller is set. The elapsed time is zero here; Start sets it.
    pub fn new(desc: Option<&Rc<AttractorDescription>>) -> Self {
        if let Some(d) = desc {
            d.add_ref();
        }
        AttractorEffect {
            ref_count: Cell::new(0),
            desc: desc.cloned(),
            pos: Cell::new([0.0; 3]),
            started: Cell::new(false),
            elapsed: Cell::new(0.0),
            dummy_occupant: RefCell::new(None),
            controller: RefCell::new(None),
        }
    }

    fn desc(&self) -> &AttractorDescription {
        self.desc.as_deref().expect("cSC4AttractorEffect: null description (null dereference in the original)")
    }

    fn occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.dummy_occupant.borrow().clone()
    }
}

/// Releases the controller and occupant when held, then releases the description, then drops the counter. Does not stop the effect.
impl Drop for AttractorEffect {
    fn drop(&mut self) {
        self.controller.get_mut().take();
        self.dummy_occupant.get_mut().take();
        if let Some(d) = &self.desc {
            d.release();
        }
    }
}

impl ComponentEffect for AttractorEffect {
    /// Does nothing if already started or if there is no occupant manager. Otherwise marks the effect started with time zero, creates a new dummy occupant (replacing and releasing any previous one), and initializes it and inserts it into the occupant manager with flag zero.
    /// With the city's manager: if the description is not a group, adds a controller built from its template name and stores it; a null result clears started. If it is a group, adds the controllers of the occupant group by name.
    /// Then sets the occupant's position from the stored position, moves the occupant, and moves its controllers.
    fn start(&self, _transition: VisualEffectTransitionType) {
        if self.started.get() {
            return;
        }
        let Some(om) = ctx().try_occupant_manager() else {
            return;
        };
        self.started.set(true);
        self.elapsed.set(0.0);
        let dummy: Rc<dyn OccupantInterface> = DummyOccupant::new();
        let old = self.dummy_occupant.replace(Some(dummy.clone()));
        drop(old);
        dummy.init();
        om.insert_occupant(Some(&dummy), 0);
        let mgr = automata_controller_manager()
            .expect("cSC4AttractorEffect::Start: null automata controller manager (null dereference in the original)");
        let d = self.desc();
        let name = EngineString::from_str(&d.name_c());
        if d.is_occupant_group.get() {
            mgr.add_controllers_from_occupant_group_by_name(&name, Some(&dummy), None);
        } else {
            let ctl = mgr.add_controller_from_template_name(Some(&dummy), &name, None);
            let old = self.controller.replace(ctl);
            drop(old);
            if self.controller.borrow().is_none() {
                self.started.set(false);
            }
        }
        let occ = self.occupant().expect("set above");
        occ.set_position(&self.pos.get());
        let om = ctx().try_occupant_manager().expect("SL::spOccupantManager read again (not tested in the original)");
        om.move_occupant(Some(&occ), false);
        mgr.move_controllers(Some(&occ));
    }

    /// Does nothing unless started. For a non-group, if a controller is held, removes it from the manager (when there is one) and releases it. For a group with a manager, removes the group's controllers by name.
    /// Then, if an occupant is held, removes it from the occupant manager (when there is one), shuts it down, and releases it. Marks the effect not started.
    fn stop(&self, _transition: VisualEffectTransitionType) {
        if !self.started.get() {
            return;
        }
        let mgr = automata_controller_manager();
        let d = self.desc();
        if !d.is_occupant_group.get() {
            let ctl = self.controller.borrow().clone();
            if let Some(ctl) = ctl {
                if let Some(mgr) = &mgr {
                    mgr.remove_controller_instance(Some(&ctl));
                }
                drop(ctl);
                self.controller.borrow_mut().take();
            }
        } else if let Some(mgr) = &mgr {
            let name = EngineString::from_str(&d.name_c());
            let occ = self.occupant();
            mgr.remove_controllers_from_occupant_group_by_name(&name, occ.as_ref());
        }
        let occ = self.occupant();
        if let Some(occ) = occ {
            if let Some(om) = ctx().try_occupant_manager() {
                om.remove_occupant(Some(&occ), false, 0);
            }
            occ.shutdown();
            drop(occ);
            self.dummy_occupant.borrow_mut().take();
        }
        self.started.set(false);
    }

    /// Reports whether the effect is started.
    fn is_started(&self) -> bool {
        self.started.get()
    }

    /// Sets the position from the transforms, using the same rule as the camera effect. If an occupant is held, sets its position and moves its controllers through the city's manager. That manager is not checked for null.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        let mut l80 =
            Transform { generation: 0, flags: effect.flags, rot: effect.rot, trans_scale: effect.trans_scale };
        l80.mul_assign(source);
        self.pos.set([l80.trans_scale[0], l80.trans_scale[1], l80.trans_scale[2]]);
        let Some(occ) = self.occupant() else {
            return;
        };
        occ.set_position(&self.pos.get());
        let mgr = automata_controller_manager().expect(
            "cSC4AttractorEffect::SetTransforms: null automata controller manager (null dereference in the original)",
        );
        mgr.move_controllers(Some(&occ));
    }

    /// Advances the elapsed time by the given seconds.
    fn apply_effect(&self, seconds: f32) {
        self.elapsed.set(seconds + self.elapsed.get());
    }

    /// Ignores float parameters and returns false.
    fn set_float_params(&self, _param: VisualEffectParamType, _values: &[f32]) -> bool {
        false
    }

    /// Ignores pointer parameters and returns false.
    fn set_void_params(&self, _param: VisualEffectParamType, _values: &[*mut std::ffi::c_void]) -> bool {
        false
    }

    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        ref_add(&self.ref_count)
    }

    /// Decrements the reference count.
    fn release(&self) -> u32 {
        ref_release(&self.ref_count)
    }
}
