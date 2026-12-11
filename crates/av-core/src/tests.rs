//! Unit tests of the machinery, over a small table of its own.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;

use crate::{Scope, ServiceTable, SlFn, SlotSet};

/// A stand-in for a game interface.
pub trait Named {
    fn name(&self) -> &'static str;
}

struct Obj(&'static str);
impl Named for Obj {
    fn name(&self) -> &'static str {
        self.0
    }
}

#[allow(dead_code, reason = "the table declares every getter; the tests use some")]
mod table {
    use super::Named;
    crate::services! {
        /// A test table: two app slots, two city slots, one view slot.
        pub struct Services;
        App {
            app, try_app, set_app: dyn Named = "spApp", set [AppCreate];
            rm, try_rm, set_rm: dyn Named = "spRM", set [AppInit1];
        }
        City {
            city, try_city, set_city: dyn Named = "spCity", set [CityCreate], reset [CityDestroy];
            lots, try_lots, set_lots: dyn Named = "spLots", set [CityInit], reset [CityShutdown];
        }
        View {
            view, try_view, set_view: dyn Named = "spView", set [View3DCreate, View3DInit], reset [View3DShutdown];
        }
    }
}
pub(crate) use table::Ctx;
pub(crate) use table::enter as enter_ctx;
pub(crate) use table::link_framework;
use table::{Services, ctx, enter};

#[allow(clippy::unnecessary_wraps, reason = "every caller feeds the result to a setter that takes an Option")]
fn obj(n: &'static str) -> Option<Rc<dyn Named>> {
    Some(Rc::new(Obj(n)))
}

fn set(slot: &'static str, by: Option<SlFn>, set: bool) -> SlotSet {
    SlotSet { slot, by, set }
}

#[test]
fn the_table_has_one_row_per_slot_in_declaration_order() {
    let rows: Vec<(&str, &str, Scope)> = Services::TABLE.iter().map(|r| (r.name, r.sl, r.scope)).collect();
    assert_eq!(
        rows,
        [
            ("app", "spApp", Scope::App),
            ("rm", "spRM", Scope::App),
            ("city", "spCity", Scope::City),
            ("lots", "spLots", Scope::City),
            ("view", "spView", Scope::View),
        ]
    );
    let view = &Services::TABLE[4];
    assert_eq!(view.set_by, [SlFn::View3DCreate, SlFn::View3DInit]);
    assert_eq!(view.reset_by, [SlFn::View3DShutdown]);
    assert_eq!(Services::TABLE[0].reset_by, []);
}

#[test]
fn getters_answer_the_stored_object_and_null_panics_with_the_sl_name() {
    let c = Rc::new(Ctx::new());
    assert!(c.try_city().is_none());
    c.set_city(obj("a city"));
    assert_eq!(c.city().name(), "a city");
    assert_eq!(c.try_city().unwrap().name(), "a city");
    assert_eq!(c.slot_is_set("spCity"), Some(true));
    assert_eq!(c.slot_is_set("spLots"), Some(false));
    assert_eq!(c.slot_is_set("spNothing"), None);
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        c.lots();
    }))
    .unwrap_err();
    assert_eq!(err.downcast_ref::<&str>().copied(), Some("SL::spLots is null (the original crashes here)"));
}

#[test]
fn writes_are_recorded_with_the_sl_function_running() {
    let c = Ctx::new();
    c.set_app(obj("before"));
    c.record_sets();
    c.set_app(obj("app"));
    c.during(SlFn::CityInit, || {
        c.set_lots(obj("lots"));
        // Nested: the innermost function is the writer, the outer one comes back after it.
        c.during(SlFn::View3DInit, || c.set_view(None));
        assert_eq!(c.running(), Some(SlFn::CityInit));
        c.set_city(None);
    });
    assert_eq!(c.running(), None);
    assert_eq!(
        c.slot_sets(),
        [
            set("spApp", None, true),
            set("spLots", Some(SlFn::CityInit), true),
            set("spView", Some(SlFn::View3DInit), false),
            set("spCity", Some(SlFn::CityInit), false),
        ]
    );
    assert_eq!(c.stop_recording().len(), 4);
    c.set_app(None);
    assert!(c.slot_sets().is_empty(), "nothing is kept once recording stops");
}

#[test]
fn the_running_function_comes_back_after_a_panic() {
    let c = Ctx::new();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.during(SlFn::AppInit1, || panic!("inside"))));
    assert!(r.is_err());
    assert_eq!(c.running(), None);
}

#[test]
fn leave_nulls_one_scope_last_slot_first_and_leave_all_goes_view_city_app() {
    let c = Ctx::new();
    type Setter = fn(&Services, Option<Rc<dyn Named>>);
    let setters: [(&'static str, Setter); 5] = [
        ("a", Services::set_app),
        ("r", Services::set_rm),
        ("c", Services::set_city),
        ("l", Services::set_lots),
        ("v", Services::set_view),
    ];
    for (s, f) in setters {
        f(&c, obj(s));
    }
    c.record_sets();
    c.leave(Scope::City);
    assert_eq!(c.slot_sets(), [set("spLots", None, false), set("spCity", None, false)]);
    assert!(c.try_app().is_some() && c.try_view().is_some());
    c.set_city(obj("c"));
    c.record_sets();
    c.leave_all();
    let order: Vec<&str> = c.slot_sets().iter().map(|s| s.slot).collect();
    assert_eq!(order, ["spView", "spCity", "spRM", "spApp"], "empty slots are not written again");
}

/// An object whose destructor reads a slot again, as City's destructor does.
struct ReadsOnDrop(Rc<RefCell<Vec<String>>>);
impl Named for ReadsOnDrop {
    fn name(&self) -> &'static str {
        "reader"
    }
}
impl Drop for ReadsOnDrop {
    fn drop(&mut self) {
        let city = ctx().try_city().map(|c| c.name());
        self.0.borrow_mut().push(format!("drop sees city {city:?}"));
    }
}

#[test]
fn replacing_an_object_drops_it_after_the_slot_holds_the_new_one() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let c = Rc::new(Ctx::new());
    let _g = enter(c.clone());
    c.set_city(Some(Rc::new(ReadsOnDrop(log.clone()))));
    c.set_city(obj("new"));
    assert_eq!(*log.borrow(), ["drop sees city Some(\"new\")"]);
}

#[test]
fn ctx_is_one_context_per_thread_and_enter_swaps_it_until_the_guard_drops() {
    ctx().set_app(obj("thread"));
    assert_eq!(ctx().app().name(), "thread");
    let mine = Rc::new(Ctx::new());
    {
        let _g = enter(mine.clone());
        assert!(ctx().try_app().is_none());
        ctx().set_rm(obj("mine"));
    }
    assert_eq!(mine.rm().name(), "mine");
    assert_eq!(ctx().app().name(), "thread");
    assert!(ctx().try_rm().is_none());
    let other = std::thread::spawn(|| ctx().try_app().is_none()).join().unwrap();
    assert!(other, "another thread has its own context");
    ctx().set_app(None);
}

static THREAD_END: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Logs(&'static str);
impl Named for Logs {
    fn name(&self) -> &'static str {
        self.0
    }
}
impl Drop for Logs {
    fn drop(&mut self) {
        let c = ctx();
        let seen = |n: Option<Rc<dyn Named>>| n.map_or("null", |n| n.name());
        THREAD_END.lock().unwrap().push(format!("{} (app {}, city {})", self.0, seen(c.try_app()), seen(c.try_city())));
    }
}

#[test]
fn at_thread_exit_the_scopes_go_view_city_app_and_destructors_still_see_the_context() {
    std::thread::spawn(|| {
        let c = ctx();
        c.set_app(Some(Rc::new(Logs("app"))));
        c.set_city(Some(Rc::new(Logs("city"))));
        c.set_view(Some(Rc::new(Logs("view"))));
    })
    .join()
    .unwrap();
    assert_eq!(
        *THREAD_END.lock().unwrap(),
        ["view (app app, city city)", "city (app app, city null)", "app (app null, city null)"]
    );
}

#[test]
fn fw_is_the_framework_of_this_thread() {
    std::thread::spawn(|| {
        assert!(ctx().try_fw().is_none());
        let fw = crate::Framework::new();
        assert!(Rc::ptr_eq(&ctx().fw(), &fw));
    })
    .join()
    .unwrap();
}

#[test]
fn sl_functions_name_the_binary_symbols_and_scopes() {
    assert_eq!(SlFn::CityInit.symbol(), "SL::OnCityInit");
    assert!(SlFn::ALL.iter().all(|f| f.symbol().starts_with("SL::On")));
    assert_eq!(SlFn::AppInit2.scope(), Scope::App);
    assert_eq!(SlFn::CityDestroy.scope(), Scope::City);
    assert_eq!(SlFn::View3DCreate.scope(), Scope::View);
}
