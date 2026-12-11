//! The COM class objects the boot's directors hand out for ported classes.
//! Each class ID is registered with a factory that returns a freshly constructed object with refcount 0. The class-object lookup queries the new object for the requested IID, which adds a reference. On a miss it adds and releases a reference, which deletes the object.
//! Here a factory is `fn() -> Box<dyn Object>`. The box is a [`ComRc`] around the `Rc` returned by the class's constructor. Every method of the Object interface is delegated to the class's own `impl Object`. Its `query_face` answers each supported IID with the `Rc<dyn Foo>` for that face. So `framework::qi` on the value COM returns yields the same faces as a direct query on the object.
//! Classes registered in the COM director's table are in [`classes`]. System services taken from COM during system setup are [`ComService`].

pub mod classes;
pub mod classes_adv;
pub mod classes_app;
pub mod classes_buffer;
pub mod classes_lib;
pub mod classes_misc;
pub mod classes_net;
pub mod classes_persist;
pub mod classes_persist_buffer;
pub mod classes_sim;
pub mod directors;
pub mod directors_automata;

use std::cell::RefCell;
use std::rc::Rc;

use framework::Object;

/// The class object of a ported class: the Rust object behind COM's box.
pub struct ComRc<T: Object + ?Sized>(pub Rc<T>);

impl<T: Object + ?Sized> Object for ComRc<T> {
    // Every slot is the class's own: its interface lookup (the face of the `Rc` it holds, whose hit
    // GetClassObject AddRefs as the original's interface lookup does) and its count.
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.0.clone().by_id(iid)
    }
    fn sync_role(self: Rc<Self>, handle: *const (), want: std::any::TypeId) -> bool {
        self.0.clone().sync_role(handle, want)
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.0),
            framework::refcount::Op::Release => framework::refcount::release(&*self.0),
            framework::refcount::Op::Get => framework::refcount::get(&*self.0),
        }
    }
}

/// `fn() -> Box<dyn Object>` for `AddCls`: `COM_Create<Class>` with the
/// Rust constructor (an expression giving `Rc<T>`, `T: Object`).
///
/// Every object it builds is stamped with a creation serial
/// ([`framework::libcxx::create_stamped`]), so containers the game orders by object pointer (the
/// simulator's agent sets) can walk these objects in the order they were created.
///
/// `com_factory!(::av_sim::flora_simulator::FloraSimulator::new())`
#[macro_export]
macro_rules! com_factory {
    ($ctor:expr) => {{
        fn factory() -> Box<dyn ::framework::Object> {
            Box::new($crate::com::ComRc(::framework::libcxx::create_stamped(|| $ctor)))
        }
        factory as fn() -> Box<dyn ::framework::Object>
    }};
}

type MakeService = Box<dyn FnOnce() -> av_base::ServiceRef>;

/// The class object of a ported system service of the table (a message server,
/// a Lua script server): the IIDs its interface answers (from the binary,
/// `tools/sc4skel.py`), and the constructor of the av_base service that
/// `AddSystemServices` adds.
///
/// Unlike the original game, the av_base service is made when `AddSystemServices` takes the
/// object ([`ComService::take_service`]) and not inside the factory. So a `GetClassObject`
/// that misses (the object is dropped) does not register the service's faces with `rz`.
/// Between the two there is only the QI the original does, so the order of what the game
/// sees is the same.
pub struct ComService {
    pub class_name: &'static str,
    handle: Rc<ComServiceHandle>,
}

/// What [`ComService`] hands out of its interface lookup for the port's concrete face: the IIDs the
/// service answers and the constructor of the av_base service (see [`com_service`]).
pub struct ComServiceHandle {
    pub class_name: &'static str,
    iids: &'static [u32],
    make: RefCell<Option<MakeService>>,
}

/// Interface ID of [`ComServiceHandle`], the concrete face of a [`ComService`]. This exists
/// only in Avenue; it is not in the original binary.
pub const IID_PORT_COM_SERVICE: u32 = 0xffff_0d30;
impl framework::object::InterfaceId for ComServiceHandle {
    const IID: u32 = IID_PORT_COM_SERVICE;
}
framework::role_slot!(ComServiceHandle);

impl Object for ComServiceHandle {}

impl ComServiceHandle {
    /// The service (made once; later calls give `None`).
    pub fn take_service(&self) -> Option<av_base::ServiceRef> {
        self.make.borrow_mut().take().map(|f| f())
    }
}

impl ComService {
    pub fn new(
        class_name: &'static str,
        iids: &'static [u32],
        make: impl FnOnce() -> av_base::ServiceRef + 'static,
    ) -> Self {
        ComService {
            class_name,
            handle: Rc::new(ComServiceHandle { class_name, iids, make: RefCell::new(Some(Box::new(make))) }),
        }
    }

    /// The service (made once; later calls give `None`).
    pub fn take_service(&self) -> Option<av_base::ServiceRef> {
        self.handle.take_service()
    }
}

impl Object for ComService {
    // The IIDs the class's interface answers (`iids`, from the binary): each hit is the same
    // object, so its face is the handle under that IID.
    framework::interfaces! { ComService {
        struct ComServiceHandle => |o| o.handle.clone(),
        _ id => |o, iid| o.handle.iids.contains(&iid).then(|| framework::answer!(dyn Object, o.handle.clone())),
    } }
}

/// The [`ComServiceHandle`] of the [`ComService`] COM returned (`None` for any other object).
pub fn com_service(obj: &Rc<dyn Object>) -> Option<Rc<ComServiceHandle>> {
    framework::object::role::<ComServiceHandle, _>(obj)
}

/// B0535: objects built by a class factory carry their creation serial, in the order the factories
/// ran, so the simulator walks agents in the order the city created them, as the original's
/// pointer-keyed agent sets do in a new city.
#[cfg(test)]
mod tests_creation_stamp {
    use std::cell::Cell;
    use std::rc::Rc;

    struct Probe;
    impl framework::Object for Probe {}

    thread_local! {
        static LAST: Cell<usize> = const { Cell::new(0) };
    }

    fn make() -> Rc<Probe> {
        let r = Rc::new(Probe);
        LAST.with(|l| l.set(Rc::as_ptr(&r) as usize));
        r
    }

    #[test]
    fn factory_objects_carry_increasing_creation_serials() {
        let f = crate::com_factory!(make());
        let first = f();
        let first_at = LAST.with(Cell::get);
        let second = f();
        let second_at = LAST.with(Cell::get);
        let s1 = framework::libcxx::creation_serial_of(first_at as *const ()).expect("first object stamped");
        let s2 = framework::libcxx::creation_serial_of(second_at as *const ()).expect("second object stamped");
        assert!(s1 < s2, "created first, ordered first: {s1} < {s2}");
        drop((first, second));
    }
}
