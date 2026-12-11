//! Exercises the COM director's class enumeration, class registration, class-object lookup, COM initialisation and director registration.
//! The expected call orders and results are those recorded for the same calls.

use framework::Object;
use framework::class_registry::COMDllDirector;
use framework::class_registry::FrameworkLookup;
use framework::refcount as count;
use std::any::Any;
use std::cell::Cell;
use std::fmt::Write;
use std::rc::Rc;

/// Test object: refs start at 0, QI 1 answers with itself.
struct Unk {
    tag: i32,
    refs: Cell<i32>,
}

impl Object for Unk {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        if iid != 1 {
            return None;
        }
        Some(framework::answer!(dyn Object, self))
    }
    fn count_op(&self, op: count::Op) -> u32 {
        match op {
            count::Op::AddRef => {
                self.refs.set(self.refs.get() + 1);
            }
            count::Op::Release => {
                self.refs.set(self.refs.get() - 1);
            }
            count::Op::Get => {}
        }
        self.refs.get().cast_unsigned()
    }
}

fn make(tag: i32) -> Box<dyn Object> {
    Box::new(Unk { tag, refs: Cell::new(0) })
}
fn create1() -> Box<dyn Object> {
    make(1)
}
fn create2() -> Box<dyn Object> {
    make(2)
}
fn create_dummy() -> Box<dyn Object> {
    make(0)
}
// The getter signature is fixed by `add_class_getter`: `Some(None)` means "answered with no object".
#[allow(clippy::option_option)]
fn get3(iid: u32) -> Option<Option<Box<dyn Object>>> {
    match iid {
        1 => Some(Some(make(3))),
        7 => Some(None),
        _ => None,
    }
}
// The getter signature is fixed by `add_class_getter`.
#[allow(clippy::option_option)]
fn get4(iid: u32) -> Option<Option<Box<dyn Object>>> {
    (iid == 1).then(|| Some(make(4)))
}

fn tag_of(o: &dyn Object) -> i32 {
    // the director answers a boxed object through its `Rc` (`com::shared_rc`)
    let rc = framework::class_registry::shared_rc(o);
    let o: &dyn Object = rc.as_deref().unwrap_or(o);
    (o as &dyn Any).downcast_ref::<Unk>().map_or(-2, |u| u.tag)
}

fn dump(d: &COMDllDirector) -> String {
    let mut line = String::new();
    d.enum_class_objects(&mut |clsid, zero| write!(line, " {clsid:x}/{zero}").unwrap());
    line
}

/// (found, tag of the object returned or -1).
fn get(d: &COMDllDirector, clsid: u32, iid: u32) -> (bool, i32) {
    match d.find_class_object(clsid, iid) {
        Some(out) => (true, out.as_deref().map_or(-1, tag_of)),
        None => (false, -1),
    }
}

/// Enumeration follows the libc++ `unordered_map` node order (newest first for small maps),
/// children come before the parent's own classes and a grandchild is visited once per path.
#[test]
fn enum_class_objects_order() {
    let mut d = COMDllDirector::new();
    assert_eq!(dump(&d), "");
    d.add_class(0x5001, create_dummy);
    assert_eq!(dump(&d), " 5001/0");
    d.add_class(0x5002, create_dummy);
    d.add_class(0x5003, create_dummy);
    assert_eq!(dump(&d), " 5003/0 5002/0 5001/0");
    // A duplicate key is not added again.
    d.add_class(0x5001, create_dummy);
    assert_eq!(dump(&d), " 5003/0 5002/0 5001/0");

    let (mut root, mut child, mut grand, mut other) =
        (COMDllDirector::new(), COMDllDirector::new(), COMDllDirector::new(), COMDllDirector::new());
    root.add_class(0x100, create_dummy);
    root.add_class(0x101, create_dummy);
    child.add_class(0x200, create_dummy);
    grand.add_class(0x300, create_dummy);
    grand.add_class(0x301, create_dummy);
    other.add_class(0x400, create_dummy);
    child.add_director(grand);
    let child = Rc::new(child);
    root.add_shared_director(child.clone());
    root.add_director(other);
    assert_eq!(dump(&root), " 301/0 300/0 301/0 300/0 200/0 400/0 101/0 100/0");
    assert_eq!(dump(&child), " 301/0 300/0 200/0");
}

/// `AddCls` type 1 (creator) and 2 (getter): the first registration of a clsid wins, a getter
/// can answer an interface without an object, and unknown clsids fail.
#[test]
fn get_class_object_creators_and_getters() {
    let mut t = COMDllDirector::new();
    t.add_class(0x10, create1);
    t.add_class_getter(0x10, get3);
    t.add_class_getter(0x20, get3);
    t.add_class(0x20, create2);
    t.add_class_getter(0x30, get4);
    assert_eq!(get(&t, 0x10, 1), (true, 1));
    assert_eq!(get(&t, 0x10, 5), (false, -1));
    assert_eq!(get(&t, 0x20, 1), (true, 3));
    assert_eq!(get(&t, 0x20, 7), (true, -1));
    assert_eq!(get(&t, 0x20, 5), (false, -1));
    assert_eq!(get(&t, 0x30, 1), (true, 4));
    assert_eq!(get(&t, 0x30, 7), (false, -1));
    assert_eq!(get(&t, 0x40, 1), (false, -1));
    assert_eq!(dump(&t), " 30/0 20/0 10/0");
}

/// `InitializeCOM(NULL)` fails; a successful call sets the framework and path of the director
/// and of the children it already has, later children inherit them, and a second call on a
/// child overrides only its own subtree.
#[test]
fn initialize_com_propagation() {
    let fw_a: FrameworkLookup = Rc::new(|_| None);
    let fw_b: FrameworkLookup = Rc::new(|_| None);
    let (path1, path2) = ("/Applications/SimCity 4.app", "/other/path");
    let state = |d: &COMDllDirector| -> (&'static str, String) {
        let who = match d.framework() {
            Some(f) if Rc::ptr_eq(&f, &fw_a) => "A",
            Some(f) if Rc::ptr_eq(&f, &fw_b) => "B",
            Some(_) => "?",
            None => "null",
        };
        (who, d.library_path().clone())
    };
    let none = ("null", String::new());
    let a_state = ("A", path1.to_string());
    let b_state = ("B", path2.to_string());

    let mut p = COMDllDirector::new();
    assert_eq!(state(&p), none);
    assert!(!p.initialize_com_null());
    assert_eq!(state(&p), none);

    let mut a = COMDllDirector::new();
    let b = Rc::new(COMDllDirector::new());
    a.add_shared_director(b.clone());
    let mut early = COMDllDirector::new();
    let early_kid = Rc::new(COMDllDirector::new());
    early.add_shared_director(early_kid.clone());
    let a = Rc::new(a);
    p.add_shared_director(a.clone());
    assert_eq!(state(&a), none);
    assert_eq!(state(&b), none);
    assert!(p.initialize_com(Some(fw_a.clone()), path1));
    for d in [&p, &*a, &*b] {
        assert_eq!(state(d), a_state);
    }
    let late = Rc::new(COMDllDirector::new());
    p.add_shared_director(late.clone());
    assert_eq!(state(&late), a_state);

    assert!(early.initialize_com(Some(fw_b.clone()), path2));
    let early = Rc::new(early);
    p.add_shared_director(early.clone());
    assert_eq!(state(&early), a_state);
    assert_eq!(state(&early_kid), a_state);

    assert!(a.initialize_com(Some(fw_b.clone()), path2));
    assert_eq!(state(&p), a_state);
    assert_eq!(state(&a), b_state);
    assert_eq!(state(&b), b_state);
}
