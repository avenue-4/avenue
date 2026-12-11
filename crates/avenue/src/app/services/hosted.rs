//! The `av_base::Service` adapters that `AddSystemServices` registers, and the call log the tests check against expected output.
//! Most engine types are not services by themselves; they have no service base class in Rust.
//! [`Hosted`] is that base: it holds the service ID and priority, the running flag, and the Init/Shutdown/OnTick/OnIdle slots forwarded to the type's own methods.
//! A class without a port is a [`Hosted`] with nothing to forward ([`Hosted::placeholder`]): it keeps its place in the priority bands and reports itself as not ported.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

type Hook = Box<dyn Fn(&Hosted) -> bool>;
type TickHook = Box<dyn Fn(&Hosted, u32) -> bool>;

/// SystemService plus the forwarded slots.
pub struct Hosted {
    pub class_name: &'static str,
    id: Cell<u32>,
    priority: i32,
    tick_priority: i32,
    running: Cell<bool>,
    this: RefCell<Weak<Hosted>>,
    init: Option<Hook>,
    shutdown: Option<Hook>,
    tick: Option<TickHook>,
    idle: Option<TickHook>,
}

impl Hosted {
    /// The tick priority is the priority passed in.
    pub fn new(class_name: &'static str, id: u32, priority: i32) -> Self {
        Hosted {
            class_name,
            id: Cell::new(id),
            priority,
            tick_priority: priority,
            running: Cell::new(false),
            this: RefCell::new(Weak::new()),
            init: None,
            shutdown: None,
            tick: None,
            idle: None,
        }
    }

    /// A class without a port: reported once (`not_ported::report`) when the
    /// original would `new` it; registered so the bands keep its place.
    pub fn placeholder(class_name: &'static str, owner: &'static str, id: u32, priority: i32) -> Rc<Hosted> {
        crate::not_ported::report(class_name, owner);
        Hosted::new(class_name, id, priority).build()
    }

    pub fn on_init(mut self, f: impl Fn(&Hosted) -> bool + 'static) -> Self {
        self.init = Some(Box::new(f));
        self
    }
    pub fn on_shutdown(mut self, f: impl Fn(&Hosted) -> bool + 'static) -> Self {
        self.shutdown = Some(Box::new(f));
        self
    }
    pub fn on_tick(mut self, f: impl Fn(&Hosted, u32) -> bool + 'static) -> Self {
        self.tick = Some(Box::new(f));
        self
    }
    pub fn on_idle(mut self, f: impl Fn(&Hosted, u32) -> bool + 'static) -> Self {
        self.idle = Some(Box::new(f));
        self
    }

    pub fn build(self) -> Rc<Hosted> {
        let rc = Rc::new(self);
        *rc.this.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    /// `this` as the framework holds it (MS2's Init adds itself to the tick).
    pub fn service_ref(&self) -> Option<av_base::ServiceRef> {
        self.this.borrow().upgrade().map(|s| s as av_base::ServiceRef)
    }
}

impl av_base::Service for Hosted {
    fn service_id(&self) -> u32 {
        self.id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.id.set(id);
    }
    fn service_priority(&self) -> i32 {
        self.priority
    }
    fn service_tick_priority(&self) -> i32 {
        self.tick_priority
    }
    fn is_service_running(&self) -> bool {
        self.running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.running.set(running);
    }
    fn init(&self) -> bool {
        self.init.as_ref().is_none_or(|f| f(self))
    }
    fn shutdown(&self) -> bool {
        self.shutdown.as_ref().is_none_or(|f| f(self))
    }
    fn on_tick(&self, n: u32) -> bool {
        self.tick.as_ref().is_none_or(|f| f(self, n))
    }
    fn on_idle(&self, n: u32) -> bool {
        self.idle.as_ref().is_none_or(|f| f(self, n))
    }
}

thread_local! {
    static CALLS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Starts recording the COM/framework calls `AddSystemServices` makes.
pub fn record_calls() {
    let _ = CALLS.try_with(|c| *c.borrow_mut() = Some(Vec::new()));
}

/// Stops recording and returns the recorded lines in call order, in the format `COM.GetClassObject <id> <id>`, `FW.AddSystemService <id>`, `FW.SetStream <n>`, `FW.GetSystemService <id> <id>`.
pub fn take_calls() -> Vec<String> {
    CALLS.try_with(|c| c.borrow_mut().take().unwrap_or_default()).unwrap_or_default()
}

pub(super) fn note(line: String) {
    let _ = CALLS.try_with(|c| {
        if let Some(v) = c.borrow_mut().as_mut() {
            v.push(line);
        }
    });
}
