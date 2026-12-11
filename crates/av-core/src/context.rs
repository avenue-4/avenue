//! [`Context`]: the slots of a services table, the record of the writes, the framework.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Deref;
use std::rc::Rc;

use framework::Object;
use framework::class_registry::ClsId;
use framework::object::{InterfaceId, RoleLookup};

use crate::slot::ErasedSlot;
use crate::table::{Recorder, Scope, SlFn, SlotInfo, SlotSet};

/// What [`services!`](crate::services) generates: the slots, their table, the recorder.
pub trait ServiceTable: Default + 'static {
    /// One row per slot, in declaration order (the order the `SL::On`* functions store them).
    const TABLE: &'static [SlotInfo];
    /// The recorder the setters report to.
    fn recorder(&self) -> &Recorder;
    /// Every slot, in the order of [`ServiceTable::TABLE`].
    fn slots(&self) -> Vec<&dyn ErasedSlot>;
    /// The system services registered in this table's context.
    fn registry(&self) -> &SystemRegistry;
}

/// The faces registered under one (service ID, IID) pair, each with the `TypeId` it is found by.
type FaceList = Vec<(TypeId, Box<dyn Any>)>;

/// The system services of a context: the ID map and the faces `GetSystemService` answers.
///
/// The table owns it ([`ServiceTable::registry`]), after its slots: the slots drop first, then the
/// services, then the faces. The typed accessors of a table read it next to the slots.
#[derive(Default)]
pub struct SystemRegistry {
    /// The system services of this context by service ID, each one asked for an interface with
    /// its interface lookup.
    system: RefCell<BTreeMap<u32, Rc<dyn Object>>>,
    /// Faces registered for one (service ID, IID) pair: what the system service lookup answers for an
    /// object whose interface lookup this port cannot ask (a test fake, a face of a concrete class).
    ///
    /// Unlike the original game, one pair can hold several faces, one per Rust type (`TypeId` of the
    /// `Rc<T>`), because while the callers migrate one interface of the original can have two Rust
    /// types (the UI script service is `av_lib::utility::UIScriptService` for the typed callers and
    /// the script crate's `RefCell<UIScriptService>` for the app's). A caller gets the face of
    /// the type it asks for; the original's interface lookup hands out one pointer.
    ///
    /// Both maps are ordered (B0312): [`SystemRegistry::remove_service`] and
    /// [`SystemRegistry::clear_services`] drop what they take in key order, and a dropped service
    /// or face may run a destructor that posts messages or looks services up. With std's
    /// `HashMap` (a per-process `RandomState`) that order changed from run to run; the original's ID
    /// map is a sorted map by service ID.
    // The set of face types is open (`add_service_face_any` takes any `Rc<T>`, keyed by its `TypeId`):
    // each entry holds its `Rc<T>` next to the `TypeId` it is found by.
    faces: RefCell<BTreeMap<(u32, u32), FaceList>>,
    /// The (service ID, IID) pairs [`SystemRegistry::service_any`] was asked for, while a test records them
    /// ([`SystemRegistry::record_lookups`]).
    lookups: RefCell<Option<Vec<(u32, u32)>>>,
}

impl SystemRegistry {
    /// Registers `obj` as the system service `sid` in the lookup. [`SystemRegistry::service`] asks it for an interface through its interface lookup.
    /// An ID that is already registered is refused, and the first service stays in place. Returns true when the service was added.
    pub fn add_service(&self, sid: u32, obj: Rc<dyn Object>) -> bool {
        let mut m = self.system.borrow_mut();
        if m.contains_key(&sid) {
            return false;
        }
        m.insert(sid, obj);
        true
    }

    /// Registers what `GetSystemService`(`sid`, `I::IID`) answers, without an interface lookup (a test
    /// fake, or a face the app built for one interface). It is looked up before the service's own
    /// The interface lookup. A second registration of the same pair and type replaces the first.
    pub fn add_service_face<I: InterfaceId + ?Sized>(&self, sid: u32, obj: Rc<I>) {
        self.put_face((sid, I::IID), TypeId::of::<Rc<I>>(), Box::new(obj));
    }

    /// [`SystemRegistry::add_service_face`] for a face whose type has no [`InterfaceId`] yet (the app's
    /// `ctx().add_service_face_any(sid, iid, Rc<T>)`): what `GetSystemService(sid, iid)` answers to
    /// a caller asking for `Rc<T>`. The registry is keyed by the pair and the `Rc<T>` type.
    pub fn add_service_face_any<T: ?Sized + 'static>(&self, sid: u32, iid: u32, obj: Rc<T>) {
        self.put_face((sid, iid), TypeId::of::<Rc<T>>(), Box::new(obj));
    }

    fn put_face(&self, key: (u32, u32), ty: TypeId, face: Box<dyn Any>) {
        let old = {
            let mut m = self.faces.borrow_mut();
            let v = m.entry(key).or_default();
            if let Some(slot) = v.iter_mut().find(|(t, _)| *t == ty) {
                Some(std::mem::replace(&mut slot.1, face))
            } else {
                v.push((ty, face));
                None
            }
        };
        drop(old);
    }

    /// Removes `sid` from the ID map, so the service and every interface reached through `sid` stop answering. Returns true when something was registered under `sid`.
    /// The framework's own lists (priority, tick, idle) are handled by `av_base::Framework::remove_system_service`, which calls this through `link_framework` (`services!`).
    pub fn remove_service(&self, sid: u32) -> bool {
        let old = self.system.borrow_mut().remove(&sid);
        let faces: Vec<Vec<(TypeId, Box<dyn Any>)>> = {
            let mut m = self.faces.borrow_mut();
            let keys: Vec<(u32, u32)> = m.keys().filter(|k| k.0 == sid).copied().collect();
            keys.into_iter().filter_map(|k| m.remove(&k)).collect()
        };
        let any = old.is_some() || !faces.is_empty();
        // after the borrows: a dropped service may look services up
        drop((old, faces));
        any
    }

    /// Drops every system service and face (the end of a test, the app's teardown).
    pub fn clear_services(&self) {
        let old = std::mem::take(&mut *self.system.borrow_mut());
        let faces = std::mem::take(&mut *self.faces.borrow_mut());
        drop((old, faces));
    }

    /// The face of type `Rc<T>` registered for `(sid, iid)`, if any.
    fn face_of<T: ?Sized + 'static>(&self, sid: u32, iid: u32) -> Option<Rc<T>> {
        let m = self.faces.borrow();
        let v = m.get(&(sid, iid))?;
        let ty = TypeId::of::<Rc<T>>();
        v.iter().find(|(t, _)| *t == ty).and_then(|(_, f)| f.downcast_ref::<Rc<T>>().cloned())
    }

    /// The service object of `sid`: the ID map's, else a face of the pair registered as the
    /// object's `Rc<dyn Object>` (the object behind the pair, asked with its interface lookup).
    fn object_of(&self, sid: u32, iid: u32) -> Option<Rc<dyn Object>> {
        if let Some(o) = self.system.borrow().get(&sid).cloned() {
            return Some(o);
        }
        self.face_of::<dyn Object>(sid, iid)
    }

    /// Returns the service registered under `sid`, asked for interface `I`, typed.
    /// The face of `I` registered for this pair is tried first. Otherwise the service's the interface lookup is used, which is also the path for a service with no `query_face`. Returns None for an unknown ID or an interface the service does not answer.
    pub fn service<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self, sid: u32) -> Option<Rc<I>> {
        if let Some(r) = self.face_of::<I>(sid, I::IID) {
            return Some(r);
        }
        framework::object::role::<I, _>(&self.object_of(sid, I::IID)?)
    }

    /// The face registered for `(sid, iid)` as an `Rc<T>`, for the untyped
    /// `GetSystemService(sid, iid)` of the callers whose `T` has no [`InterfaceId`] yet: the face,
    /// then the service's the interface lookup (its face read as `Rc<T>`).
    pub fn service_any<T: framework::concrete_slot::Role + ?Sized + 'static>(
        &self,
        sid: u32,
        iid: u32,
    ) -> Option<Rc<T>> {
        if let Some(v) = self.lookups.borrow_mut().as_mut() {
            v.push((sid, iid));
        }
        if let Some(r) = self.face_of::<T>(sid, iid) {
            return Some(r);
        }
        let obj = self.object_of(sid, iid)?;
        // the service's the interface lookup through its `Rc` (Object::face)
        obj.by_id(iid)?.role::<T>()
    }

    /// The face of type `Rc<T>` registered for `(sid, iid)`, for the services whose `T` is a
    /// concrete type that is only ever registered as a face (a `RefCell` wrapper, a server struct):
    /// there is no object behind the pair to ask, so nothing else is tried.
    pub fn service_face<T: ?Sized + 'static>(&self, sid: u32, iid: u32) -> Option<Rc<T>> {
        if let Some(v) = self.lookups.borrow_mut().as_mut() {
            v.push((sid, iid));
        }
        self.face_of::<T>(sid, iid)
    }

    /// Starts (or restarts) recording the (SID, IID) pairs [`SystemRegistry::service_any`] is asked for.
    pub fn record_lookups(&self) {
        *self.lookups.borrow_mut() = Some(Vec::new());
    }

    /// Stops recording and returns the pairs in call order.
    pub fn take_lookups(&self) -> Vec<(u32, u32)> {
        self.lookups.borrow_mut().take().unwrap_or_default()
    }
}

/// The game context: the SL globals of a [`ServiceTable`] `S` (read through `Deref`:
/// `ctx().lot_manager()`), which `SL::On`* function is writing them, and the framework.
///
/// A value: boot uses the one of the game thread ([`current`](crate::current)), a test can build
/// its own and [`enter`](crate::enter) it.
pub struct Context<S: ServiceTable> {
    services: S,
}

impl<S: ServiceTable> Default for Context<S> {
    fn default() -> Self {
        Context { services: S::default() }
    }
}

impl<S: ServiceTable> Deref for Context<S> {
    type Target = S;
    fn deref(&self) -> &S {
        &self.services
    }
}

impl<S: ServiceTable> Context<S> {
    /// Every slot null, nothing recorded.
    pub fn new() -> Self {
        Self::default()
    }

    /// The services table.
    pub fn table(&self) -> &'static [SlotInfo] {
        S::TABLE
    }

    /// Runs `body` as the `SL::On`* function `f`: the slot writes inside it are recorded as `f`'s.
    /// The ported `SL::On`* functions wrap their body in it; it changes nothing else.
    pub fn during<R>(&self, f: SlFn, body: impl FnOnce() -> R) -> R {
        let _g = self.recorder().enter(f);
        body()
    }

    /// The `SL::On`* function running now.
    pub fn running(&self) -> Option<SlFn> {
        self.recorder().running()
    }

    /// Starts recording every slot write (what [`Context::slot_sets`] answers).
    pub fn record_sets(&self) {
        self.recorder().start();
    }

    /// The writes since [`Context::record_sets`], in order.
    pub fn slot_sets(&self) -> Vec<SlotSet> {
        self.recorder().sets()
    }

    /// Stops recording; the writes recorded.
    pub fn stop_recording(&self) -> Vec<SlotSet> {
        self.recorder().stop()
    }

    /// Whether the slot of the SL global `sl` (`"spCity"`) holds an object; None when the table
    /// has no such global.
    pub fn slot_is_set(&self, sl: &str) -> Option<bool> {
        let i = S::TABLE.iter().position(|r| r.sl == sl)?;
        Some(self.slots()[i].is_set())
    }

    /// Nulls every slot of `scope`, the last declared first, recording each one that held an
    /// object. The `SL::On`* functions keep their own order; this is the port's teardown (the
    /// end of the game thread), which the original game never runs.
    pub fn leave(&self, scope: Scope) {
        let slots = self.slots();
        for (row, slot) in S::TABLE.iter().zip(slots).rev() {
            if row.scope == scope && slot.is_set() {
                self.recorder().note(row.sl, false);
                slot.clear();
            }
        }
    }

    /// Leaves the static classes, then the view, the city and the app scopes, in this order
    /// (docs/ARCHITECTURE-TARGET.md 2.4): what goes away first is what depends on the rest (a
    /// static class's functions read the other slots).
    pub fn leave_all(&self) {
        self.leave(Scope::Static);
        self.leave(Scope::View);
        self.leave(Scope::City);
        self.leave(Scope::App);
    }

    /// Registers `obj` as the system service `sid` ([`SystemRegistry::add_service`]).
    pub fn add_service(&self, sid: u32, obj: Rc<dyn Object>) -> bool {
        self.registry().add_service(sid, obj)
    }

    /// Adds a COM service. `svc` is recorded in the framework `fw`'s lists, and is refused when its ID is taken, leaving the first service in place.
    /// Then `obj`, the object whose interface answers for the service, is registered in the lookup under the same ID. The framework's `remove_system_service` takes it out of both (`link_framework`). Returns true when it was added.
    pub fn add_system_service(&self, fw: &av_base::Framework, svc: av_base::ServiceRef, obj: Rc<dyn Object>) -> bool {
        if svc.is_busy() {
            return false;
        }
        let sid = svc.service_id();
        if !fw.add_system_service(svc) {
            return false;
        }
        let old = self.registry().system.borrow_mut().insert(sid, obj);
        drop(old);
        true
    }

    /// Registers what `GetSystemService`(`sid`, `I::IID`) answers ([`SystemRegistry::add_service_face`]).
    pub fn add_service_face<I: InterfaceId + ?Sized>(&self, sid: u32, obj: Rc<I>) {
        self.registry().add_service_face::<I>(sid, obj);
    }

    /// [`Context::add_service_face`] for a face whose type has no [`InterfaceId`] yet
    /// ([`SystemRegistry::add_service_face_any`]).
    pub fn add_service_face_any<T: ?Sized + 'static>(&self, sid: u32, iid: u32, obj: Rc<T>) {
        self.registry().add_service_face_any::<T>(sid, iid, obj);
    }

    /// Removes `sid` from the ID map ([`SystemRegistry::remove_service`]).
    pub fn remove_service(&self, sid: u32) -> bool {
        self.registry().remove_service(sid)
    }

    /// Drops every system service and face (the end of a test, the app's teardown).
    pub fn clear_services(&self) {
        self.registry().clear_services();
    }

    /// The service registered under `sid`, asked for interface `I` ([`SystemRegistry::service`]).
    pub fn service<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self, sid: u32) -> Option<Rc<I>> {
        self.registry().service::<I>(sid)
    }

    /// The face registered for `(sid, iid)` as an `Rc<T>` ([`SystemRegistry::service_any`]).
    pub fn service_any<T: framework::concrete_slot::Role + ?Sized + 'static>(
        &self,
        sid: u32,
        iid: u32,
    ) -> Option<Rc<T>> {
        self.registry().service_any::<T>(sid, iid)
    }

    /// The face registered for `(sid, iid)` as an `Rc<T>`, with no fallback
    /// ([`SystemRegistry::service_face`]).
    pub fn service_face<T: ?Sized + 'static>(&self, sid: u32, iid: u32) -> Option<Rc<T>> {
        self.registry().service_face::<T>(sid, iid)
    }

    /// Starts (or restarts) recording the (SID, IID) pairs [`Context::service_any`] is asked for.
    pub fn record_lookups(&self) {
        self.registry().record_lookups();
    }

    /// Stops recording and returns the pairs in call order.
    pub fn take_lookups(&self) -> Vec<(u32, u32)> {
        self.registry().take_lookups()
    }

    /// Creates a class object for `clsid` through the framework's COM and asks it for interface `I`, typed. Returns None without a framework, for an unknown CLSID, or when the created object does not answer `I`, in which case it is discarded.
    pub fn create<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self, clsid: ClsId) -> Option<Rc<I>> {
        let fw = self.try_fw()?;
        let obj = fw.com_ref().get_class_object_rc(clsid, I::IID)?;
        framework::object::role::<I, _>(&obj)
    }

    /// `COM()->GetClassObject(clsid, iid, (void**)&p)` with `p` typed by the caller (the untyped
    /// form of [`Context::create`], as [`Context::service_any`] is of [`Context::service`]): the
    /// face the object's interface lookup(iid) gives, read as `Rc<T>`. None without a framework, for
    /// an unknown CLSID, or when the object does not answer `iid`. The reference the
    /// The interface lookup took is the caller's (as `p` holds it in the original).
    pub fn create_any<T: framework::concrete_slot::Role + ?Sized + 'static>(
        &self,
        clsid: ClsId,
        iid: u32,
    ) -> Option<Rc<T>> {
        let fw = self.try_fw()?;
        let obj = fw.com_ref().get_class_object_rc(clsid, iid)?;
        obj.by_id(iid)?.role::<T>()
    }

    /// Returns the framework of the current thread. Panics when there is none, since calling through a missing framework would crash.
    pub fn fw(&self) -> Rc<av_base::Framework> {
        self.try_fw().expect("RZGetFramework() is null (the original crashes here)")
    }

    /// `GetFramework()`, None before the framework exists (the callers that test it).
    pub fn try_fw(&self) -> Option<Rc<av_base::Framework>> {
        av_base::Framework::current()
    }
}
