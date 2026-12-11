//! Stand-in for the framework's service lookup while the framework crate has no service registry: services are kept per thread, keyed by their service ID, as the reference-counted interface the callers ask for (e.g. `Rc<dyn GraphicSystem2Interface>`).
//! The graphic module runs on a single thread, hence thread-local storage.

use framework::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;

use crate::draw::{DrawSystemImpl, DrawSystemInterface};
use crate::font::{FontSysImpl, GraphicSystemColors, LanguageManagerInterface};
use crate::ids;
use crate::simgl::graphic_system::{GraphicSystem2Interface, GraphicSystemImpl};

/// One registered service: the closed set of views the graphic module and
/// its hosts register and look up (ARCHITECTURE "Type-safe seams", S: a
/// closed enum instead of a `dyn Any` slot).
#[derive(Clone)]
pub enum Service {
    GraphicSystem2(Rc<dyn GraphicSystem2Interface>),
    GraphicSystem(Rc<GraphicSystemImpl>),
    GraphicSystemColors(Rc<dyn GraphicSystemColors>),
    DrawSystem(Rc<dyn DrawSystemInterface>),
    DrawSystemImpl(Rc<DrawSystemImpl>),
    FontSys(Rc<FontSysImpl>),
    LanguageManager(Rc<dyn LanguageManagerInterface>),
    MessageServer(MessageServer),
}

/// A type the registry holds (one variant of [`Service`] each): `KIND`
/// keeps one value per (service ID, kind), as before per (ID, type).
pub trait ServiceValue: Clone + Sized {
    const KIND: u8;
    fn wrap(self) -> Service;
    fn unwrap(s: &Service) -> Option<Self>;
}

macro_rules! service_value {
    ($($t:ty => $v:ident = $k:expr;)+) => {
        $(impl ServiceValue for $t {
            const KIND: u8 = $k;
            fn wrap(self) -> Service {
                Service::$v(self)
            }
            fn unwrap(s: &Service) -> Option<Self> {
                match s {
                    Service::$v(v) => Some(v.clone()),
                    _ => None,
                }
            }
        })+
    };
}

service_value! {
    Rc<dyn GraphicSystem2Interface> => GraphicSystem2 = 0;
    Rc<GraphicSystemImpl> => GraphicSystem = 1;
    Rc<dyn GraphicSystemColors> => GraphicSystemColors = 2;
    Rc<dyn DrawSystemInterface> => DrawSystem = 3;
    Rc<DrawSystemImpl> => DrawSystemImpl = 4;
    Rc<FontSysImpl> => FontSys = 5;
    Rc<dyn LanguageManagerInterface> => LanguageManager = 6;
    MessageServer => MessageServer = 7;
}

type Registry = HashMap<(u32, u8), Service>;

/// The registry of one thread. When the thread ends, whatever is still
/// registered is leaked instead of dropped: destroying a GPU device from a
/// thread-local destructor reaches other thread-locals (the Metal backend's
/// autorelease pool) that may already be gone. Call [`clear`] for an
/// orderly teardown.
struct Services(RefCell<Registry>);

impl Drop for Services {
    fn drop(&mut self) {
        std::mem::forget(std::mem::take(self.0.get_mut()));
    }
}

thread_local! {
    static SERVICES: Services = Services(RefCell::new(HashMap::default()));
}

/// Registers `value` under `id`; one value per (id, type).
pub fn register<T: ServiceValue>(id: u32, value: T) {
    SERVICES.with(|s| s.0.borrow_mut().insert((id, T::KIND), value.wrap()));
}

/// GetSystemService(id, iid): the value registered under `id` as `T`.
/// None as well once the thread's registry is being torn down (objects
/// dropped then, like buffer caches, still look services up).
pub fn get<T: ServiceValue>(id: u32) -> Option<T> {
    SERVICES.try_with(|s| s.0.try_borrow().ok()?.get(&(id, T::KIND)).and_then(T::unwrap)).ok().flatten()
}

pub fn unregister<T: ServiceValue>(id: u32) {
    // Take the value out first: dropping it may look services up.
    let v = SERVICES.with(|s| s.0.borrow_mut().remove(&(id, T::KIND)));
    drop(v);
}

/// Drops every registered service (the framework's service shutdown).
pub fn clear() {
    let all = SERVICES.with(|s| std::mem::take(&mut *s.0.borrow_mut()));
    drop(all);
}

/// `AddSystemService` for the graphic system: registered as
/// GraphicSystem2Interface, what `GS()` callers query, and as the concrete
/// type for the slots outside that interface (DrawFontRenderer calls
/// `ConvertNativeValueToRGB`, slot 36 of GraphicSystemImpl).
pub fn register_graphic_system(gs: &Rc<GraphicSystemImpl>) {
    let gs2: Rc<dyn GraphicSystem2Interface> = gs.clone();
    register(ids::SERVICE_GZGRAPHICSYSTEM, gs2);
    register(ids::SERVICE_GZGRAPHICSYSTEM, gs.clone());
}

/// SysServPtr<MessageServer2Interface, 1696765127, 83526747>: the framework's message server as
/// the graphic module reaches it (the host registers the one it created, under its service ID).
pub type MessageServer = Rc<dyn framework::message2::MessageServer2Interface>;

/// The message server, if one is registered.
pub fn message_server() -> Option<MessageServer> {
    get::<MessageServer>(framework::accessor::SVC_MESSAGE_SERVER2.service_id)
}

/// MessagePost(new StandardMessage(type), false) on the message server. Without a server
/// there is no message.
pub fn post_message(msg_type: u32) {
    let Some(server) = message_server() else { return };
    let msg: framework::message2::MessageRef = framework::message2::StandardMessage::with_type(msg_type);
    server.message_post(&msg, false);
}

/// `GS()` queried for GraphicSystem2Interface.
pub fn graphic_system() -> Option<Rc<dyn GraphicSystem2Interface>> {
    get::<Rc<dyn GraphicSystem2Interface>>(ids::SERVICE_GZGRAPHICSYSTEM)
}

/// SysServPtr<FontSysInterface, 6764896, 543635808>.
pub fn font_system() -> Option<Rc<FontSysImpl>> {
    get::<Rc<FontSysImpl>>(crate::font::ids::SERVICE_GZFONTSYS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_keeps_one_value_per_id_and_kind() {
        clear();
        let gs = GraphicSystemImpl::new();
        register_graphic_system(&gs);
        // both views under one ID, each read back as its own kind
        assert!(get::<Rc<GraphicSystemImpl>>(ids::SERVICE_GZGRAPHICSYSTEM).is_some_and(|g| Rc::ptr_eq(&g, &gs)));
        assert!(graphic_system().is_some());
        assert!(get::<Rc<FontSysImpl>>(ids::SERVICE_GZGRAPHICSYSTEM).is_none());
        let fs = FontSysImpl::new();
        register(crate::font::ids::SERVICE_GZFONTSYS, fs.clone());
        assert!(font_system().is_some_and(|f| Rc::ptr_eq(&f, &fs)));
        unregister::<Rc<dyn GraphicSystem2Interface>>(ids::SERVICE_GZGRAPHICSYSTEM);
        assert!(graphic_system().is_none());
        assert!(get::<Rc<GraphicSystemImpl>>(ids::SERVICE_GZGRAPHICSYSTEM).is_some());
        clear();
        assert!(font_system().is_none());
        assert!(get::<Rc<GraphicSystemImpl>>(ids::SERVICE_GZGRAPHICSYSTEM).is_none());
    }
}
