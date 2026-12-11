//! The data view creates its custom view (the underground views make the surface networks
//! translucent) from a class object that the game's COM wraps, so the view must be resolved through
//! the object's own interface lookup.
use std::cell::Cell;
use std::rc::Rc;

use av_iface::CustomView;
use av_testkit::World;
use framework::Object;
use framework::class_registry::ComClass;

use super::data_view_seams::gzcom_create;

const CLSID_TEST_VIEW: u32 = 0x6a19_bdd8;

thread_local! {
    static INITS: Cell<u32> = const { Cell::new(0) };
    static SHUTDOWNS: Cell<u32> = const { Cell::new(0) };
}

/// A custom view that counts its initialisations and shutdowns.
struct CountingView;

impl Object for CountingView {
    framework::interfaces! { CountingView { dyn CustomView, dyn Object } }
}

impl CustomView for CountingView {
    fn init_custom_view(&self) -> bool {
        INITS.set(INITS.get() + 1);
        true
    }
    fn shutdown_custom_view(&self) -> bool {
        SHUTDOWNS.set(SHUTDOWNS.get() + 1);
        true
    }
    fn refresh_custom_view(&self) {}
}

/// The class object as the game's COM hands it out: a wrapper that forwards the interface lookup to
/// the object it holds and does not publish any interface itself.
struct WrappedClassObject(Rc<CountingView>);

impl Object for WrappedClassObject {
    fn by_id(self: Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.0.clone().by_id(iid)
    }
    fn sync_role(self: Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        self.0.clone().sync_role(handle, want)
    }
}

fn make_view() -> Rc<dyn Object> {
    let view = Rc::new(CountingView);
    framework::concrete_slot::publish_role(&(view.clone() as Rc<dyn CustomView>));
    Rc::new(WrappedClassObject(view))
}

/// Selecting an underground tool creates the custom view from the data view's class id, then
/// initialises it; leaving the view shuts it down. A wrapped class object must still yield the view,
/// otherwise the surface networks never turn translucent.
#[test]
fn custom_view_from_a_wrapped_class_object_is_created_and_driven() {
    INITS.set(0);
    SHUTDOWNS.set(0);
    let _w = World::builder().classes(&[ComClass::new(CLSID_TEST_VIEW, make_view)]).build();
    let view = gzcom_create(CLSID_TEST_VIEW, <dyn CustomView as framework::object::InterfaceId>::IID)
        .expect("the wrapped class object must answer the custom-view interface");
    assert!(view.init_custom_view());
    assert!(view.shutdown_custom_view());
    assert_eq!((INITS.get(), SHUTDOWNS.get()), (1, 1));
}
