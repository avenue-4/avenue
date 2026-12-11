//! [`FakeAdvisorSystem`]: the advisor system that advisors talk to, installed in the World's `advisor_system` slot.
//! It records what the advisors hand it: the Lua globals and locals set via SetGlobalValue/SetLocalValue (the variables the advice triggers read), the events sent via `PushEvent`, and the event subscriptions.
//! It has no scripting context (`GetScriptingContext` returns null), as before Init.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use av_api::*;
use framework::Object;
use framework::random::Random;

/// A `PushEvent` call: the event id and its subject.
type PushedEvent = (i32, Option<Rc<dyn AdviceSubjectInterface>>);

/// An AdvisorSystemInterface that records the advisors' calls.
pub struct FakeAdvisorSystem {
    /// SetGlobalValue(name, double), in call order.
    pub globals: RefCell<Vec<(String, f64)>>,
    /// SetLocalValue(name, double, subject): name, value and whether a subject came.
    pub locals: RefCell<Vec<(String, f64, bool)>>,
    /// PushEvent(id, subject): id and the subject.
    pub events: RefCell<Vec<PushedEvent>>,
    /// `SubscribeToEvent` (true) / `UnsubscribeFromEvent` (false) event IDs, in call order.
    pub event_subscriptions: RefCell<Vec<(i32, bool)>>,
    /// What `GetAdvicePopupPriorityThreshold` answers.
    pub popup_threshold: Cell<i32>,
    random: RefCell<Random>,
}

impl FakeAdvisorSystem {
    pub fn rc() -> Rc<FakeAdvisorSystem> {
        Rc::new(FakeAdvisorSystem {
            globals: RefCell::default(),
            locals: RefCell::default(),
            events: RefCell::default(),
            event_subscriptions: RefCell::default(),
            popup_threshold: Cell::new(100),
            random: RefCell::new(Random::new(0)),
        })
    }

    /// The last value `SetGlobalValue` gave `name`.
    pub fn global(&self, name: &str) -> Option<f64> {
        self.globals.borrow().iter().rev().find(|(n, _)| n == name).map(|(_, v)| *v)
    }

    /// The names `SetGlobalValue` got, in call order.
    pub fn global_names(&self) -> Vec<String> {
        self.globals.borrow().iter().map(|(n, _)| n.clone()).collect()
    }

    /// The last value `SetLocalValue` gave `name`.
    pub fn local(&self, name: &str) -> Option<f64> {
        self.locals.borrow().iter().rev().find(|(n, _, _)| n == name).map(|(_, v, _)| *v)
    }

    /// The event IDs of `PushEvent`, in call order.
    pub fn event_ids(&self) -> Vec<i32> {
        self.events.borrow().iter().map(|(id, _)| *id).collect()
    }
}

impl Object for FakeAdvisorSystem {}

impl FakeAdvisorSystemInterface for FakeAdvisorSystem {
    fn get_random(&self) -> &RefCell<Random> {
        &self.random
    }
    fn get_scripting_context(&self) -> Option<Rc<dyn LuaInterface>> {
        None
    }
    fn get_advisors(&self) -> BTreeMap<i32, Rc<dyn AdvisorInterface>> {
        BTreeMap::new()
    }
    fn get_advisor(&self, _a0: i32) -> Option<Rc<dyn AdvisorInterface>> {
        None
    }
    fn set_global_value(&self, name: &str, value: f64) -> bool {
        self.globals.borrow_mut().push((name.to_string(), value));
        true
    }
    fn set_local_value(&self, name: &str, local_value: f64, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        self.locals.borrow_mut().push((name.to_string(), local_value, subject.is_some()));
        true
    }
    fn push_event(&self, event: i32, subject: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool {
        self.events.borrow_mut().push((event, subject.cloned()));
        true
    }
    fn subscribe_to_event(&self, event: i32, _a1: Option<&Rc<dyn AdvisorInterface>>) -> bool {
        self.event_subscriptions.borrow_mut().push((event, true));
        true
    }
    fn unsubscribe_from_event(&self, event: i32, _a1: Option<&Rc<dyn AdvisorInterface>>) -> bool {
        self.event_subscriptions.borrow_mut().push((event, false));
        true
    }
    fn get_advice_popup_priority_threshold(&self) -> i32 {
        self.popup_threshold.get()
    }
    fn get_context_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        None
    }
}

/// `COM()->GetClassObject(clsid, I::IID)` on the current World's context (the one a live
/// [`World`](crate::World) entered): for the plain `fn` factories a [`RamSegment`](crate::RamSegment)
/// takes (`register_class`), which cannot borrow the World.
pub fn gzcom_create<I: framework::object::InterfaceId + framework::concrete_slot::Role + ?Sized>(
    clsid: u32,
) -> Option<Rc<I>> {
    av_api::services::ctx().create::<I>(clsid)
}

/// A class object a test hands out from a COM class getter (`AddCls` type 2,
/// `framework::class_registry::ClassObjectGetter`): it answers `I`'s IID with the test's own object, so the
/// code under test reaches it through `ctx().create::<I>(clsid)` exactly as it reaches the
/// game's class. Cloning the `Rc` stands in for the `AddRef` the original's interface lookup does.
pub struct ClassObject<I: ?Sized>(pub Rc<I>);

impl<I: framework::object::InterfaceId + ?Sized + 'static> Object for ClassObject<I> {
    /// Asked for `I`, the class object stands for the test's object.
    fn sync_role(self: std::rc::Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        if want != std::any::TypeId::of::<I>() {
            return false;
        }
        framework::concrete_slot::set_role_at::<I>(handle, Some(&self.0));
        true
    }
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        (iid == I::IID).then_some(self as framework::DynObj)
    }
}

impl<I: framework::object::InterfaceId + ?Sized + 'static> ClassObject<I> {
    /// The object a getter hands out for `obj`: `Some(Box<ClassObject<I>>)`.
    pub fn boxed(obj: Rc<I>) -> Option<Box<dyn Object>> {
        Some(Box::new(ClassObject(obj)))
    }
}

/// A framework for a unit test. It is installed as the current framework so that `ctx().create` can find its COM classes, with `getter` registered for `clsid` on the root director. Keep the `Rc` alive for the test.
pub fn framework_with_class_getter(
    clsid: u32,
    getter: framework::class_registry::ClassObjectGetter,
) -> Rc<av_base::Framework> {
    let fw = av_base::Framework::new();
    fw.com().root_director_mut().add_class_getter(clsid, getter);
    fw
}
