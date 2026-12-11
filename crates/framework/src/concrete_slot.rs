//! Typed slots for the objects a crate publishes behind an interface.
//!
//! A crate that creates an object and hands it out as `Rc<dyn Foo>` sometimes needs the struct
//! back, for methods the interface does not carry. Instead of asking the object to cast itself, the
//! creating crate keeps its own `Rc<Foo>` here when it builds the object and reads it back by
//! identity. The slot is typed, so nothing is downcast: the answer is the same `Rc` the crate made.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::{Rc, Weak};

/// Fast multiplicative mixer for pointer addresses (`usize` keys only). `ConcreteSlot`'s index is
/// lookup-only and never iterated, so a cheap non-cryptographic pointer hasher keeps identical
/// observable behaviour while avoiding SipHash on every message/QI dispatch.
#[derive(Default)]
struct PtrHasher(u64);

impl Hasher for PtrHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(b);
        }
        self.0 = h;
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        let x = (i as u64).wrapping_shr(4).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = x ^ (x >> 32);
    }
}

/// The live objects of one concrete type, found again from any handle to the same object.
///
/// Entries are weak, so the slot never keeps an object alive; a dead entry still pins its
/// allocation until it is pruned, which is what makes the address a safe identity. Lookups go
/// through an address index, so a slot stays cheap with many thousands of live objects, and dead
/// entries are swept each time the slot has doubled since the last sweep.
///
/// What the slot allocates depends only on the sequence of calls, never on the addresses
/// themselves (entries are kept and swept in publication order; the index uses a fixed hasher and
/// is refilled rather than edited), and it is allocated as presentation data, apart from the
/// simulation's objects. Two runs of the same simulation therefore lay out their objects
/// identically.
pub struct ConcreteSlot<T: ?Sized> {
    state: RefCell<State<T>>,
}

struct State<T: ?Sized> {
    /// The published objects with their identities, in publication order.
    entries: Vec<(usize, Weak<T>)>,
    /// Identity to position in `entries`. None until the first publication.
    index: Option<HashMap<usize, usize, BuildHasherDefault<PtrHasher>>>,
    /// The number of entries at which the next sweep runs.
    sweep_at: usize,
}

/// The slot size below which no sweep of dead entries is worth its cost.
const MIN_SWEEP: usize = 16;

impl<T: ?Sized> ConcreteSlot<T> {
    /// An empty slot (usable in a `thread_local!` const initialiser).
    pub const fn new() -> Self {
        Self { state: RefCell::new(State { entries: Vec::new(), index: None, sweep_at: MIN_SWEEP }) }
    }

    /// Records an object under its own identity. Called once by the code that creates it.
    pub fn publish(&self, obj: &Rc<T>) {
        self.publish_as(Rc::as_ptr(obj).cast(), obj);
    }

    /// Records an object under the identity of another one that stands for it: a wrapper that
    /// embeds `obj` and is the handle callers hold.
    pub fn publish_as(&self, identity: *const (), obj: &Rc<T>) {
        // The slot's own tables are bookkeeping, not simulation state. How many objects were
        // published before a given point depends on what has been drawn so far (resources load
        // on first draw), so the tables grow at points that differ between runs; allocating them
        // as presentation data keeps that growth from ever sitting between simulation objects.
        let _bookkeeping = crate::clock::begin_presentation();
        let mut state = self.state.borrow_mut();
        let State { entries, index, sweep_at } = &mut *state;
        let index = index.get_or_insert_with(HashMap::default);
        if entries.len() >= *sweep_at {
            entries.retain(|(id, w)| *id != 0 && w.strong_count() > 0);
            index.clear();
            index.extend(entries.iter().enumerate().map(|(at, (id, _))| (*id, at)));
            *sweep_at = (entries.len() * 2).max(MIN_SWEEP);
        }
        index.insert(identity.addr(), entries.len());
        entries.push((identity.addr(), Rc::downgrade(obj)));
    }

    /// Records an object under its own identity unless a live object is already recorded there.
    /// For code that hands the same object out many times and publishes it each time.
    /// Makes `obj` the object behind `identity`, replacing whatever was published for it; `None`
    /// withdraws the publication.
    pub fn set_at(&self, identity: *const (), obj: Option<&Rc<T>>) {
        let at = self.state.borrow().index.as_ref().and_then(|i| i.get(&identity.addr()).copied());
        match (at, obj) {
            (None, None) => {}
            (None, Some(obj)) => self.publish_as(identity, obj),
            (Some(at), Some(obj)) => {
                let mut state = self.state.borrow_mut();
                let entry = &mut state.entries[at].1;
                if !std::ptr::addr_eq(entry.as_ptr(), Rc::as_ptr(obj)) {
                    *entry = Rc::downgrade(obj);
                }
            }
            (Some(at), None) => {
                let mut state = self.state.borrow_mut();
                // The entry stays in the list under an identity nothing asks for, until a sweep
                // finds its object gone.
                state.entries[at].0 = 0;
                if let Some(index) = state.index.as_mut() {
                    index.remove(&identity.addr());
                }
            }
        }
    }

    pub fn publish_once(&self, obj: &Rc<T>) {
        if self.get_at(Rc::as_ptr(obj).cast()).is_none() {
            self.publish(obj);
        }
    }

    /// The object recorded under the identity of `handle`, or None when this crate did not create it.
    pub fn get<I: ?Sized>(&self, handle: &Rc<I>) -> Option<Rc<T>> {
        self.get_at(Rc::as_ptr(handle).cast())
    }

    /// The object recorded under `identity`, for callers that hold a plain reference to the
    /// object rather than an `Rc`.
    pub fn get_at(&self, identity: *const ()) -> Option<Rc<T>> {
        let state = self.state.borrow();
        let at = *state.index.as_ref()?.get(&identity.addr())?;
        state.entries[at].1.upgrade()
    }
}

/// Gives a type its own [`ConcreteSlot`]: `Type::publish_concrete(&rc)` for the code that creates
/// an object, and `Type::concrete(&handle)` for the code that later holds it behind an interface.
///
/// ```ignore
/// crate::concrete_slot!(SC4Foo);
/// let foo = Rc::new(SC4Foo::default());
/// SC4Foo::publish_concrete(&foo);
/// let face: Rc<dyn ISC4Foo> = foo.clone();
/// assert!(SC4Foo::concrete(&face).is_some());
/// ```
#[macro_export]
macro_rules! concrete_slot {
    ($ty:ty) => {
        impl $ty {
            fn with_concrete_slot<R>(f: impl FnOnce(&$crate::concrete_slot::ConcreteSlot<$ty>) -> R) -> R {
                ::std::thread_local! {
                    static SLOT: $crate::concrete_slot::ConcreteSlot<$ty> =
                        const { $crate::concrete_slot::ConcreteSlot::new() };
                }
                $crate::concrete_slot::with_slot(&SLOT, f)
            }

            /// Records a newly created object so [`concrete`](Self::concrete) can find it again.
            #[allow(dead_code, reason = "not every type that invokes the macro uses every accessor")]
            pub fn publish_concrete(obj: &::std::rc::Rc<$ty>) {
                Self::with_concrete_slot(|s| s.publish(obj));
            }

            /// Records `obj` under the identity of `wrapper`, an object that embeds it and is the
            /// handle some callers hold, so [`concrete`](Self::concrete) answers for both.
            #[allow(dead_code, reason = "not every type that invokes the macro uses every accessor")]
            pub fn publish_concrete_as<W: ?Sized>(wrapper: &::std::rc::Rc<W>, obj: &::std::rc::Rc<$ty>) {
                Self::with_concrete_slot(|s| s.publish_as(::std::rc::Rc::as_ptr(wrapper).cast(), obj));
            }

            /// The object behind an interface handle, read from this type's own typed slot. None
            /// for a handle to an object of another type.
            #[allow(dead_code, reason = "not every type that invokes the macro uses every accessor")]
            pub fn concrete<I: ?Sized>(handle: &::std::rc::Rc<I>) -> ::core::option::Option<::std::rc::Rc<$ty>> {
                Self::with_concrete_slot(|s| s.get(handle))
            }

            /// [`concrete`](Self::concrete) for a caller that holds a plain reference to the object.
            #[allow(dead_code, reason = "not every type that invokes the macro uses every accessor")]
            pub fn concrete_of<I: ?Sized>(obj: &I) -> ::core::option::Option<::std::rc::Rc<$ty>> {
                Self::with_concrete_slot(|s| s.get_at(::std::ptr::from_ref(obj).cast()))
            }
        }
    };
}

/// An interface whose objects can be found again from an opaque handle to the same object.
///
/// Some objects travel as a bare identity: the payload of a message, the owner of a model, the
/// subject of an advice. The code that puts an object there knows its interface and publishes it
/// with [`publish_role`]; the code that takes the handle out asks [`role_of`] for that interface.
/// The slot is typed per interface, so the answer is the very `Rc` that was published.
/// [`role_slot!`] implements this for an interface, next to its trait.
pub trait Role: 'static {
    /// The number data names this interface by, for the interfaces that have one
    /// ([`InterfaceId`](crate::object::InterfaceId)).
    const ID: Option<u32> = None;
    /// Runs `f` with this interface's slot.
    fn with_role_slot<R>(f: impl FnOnce(&ConcreteSlot<Self>) -> R) -> R;
}

/// Records `obj` as the `I` behind any handle to the same object. Publishing an object again is
/// free of side effects.
pub fn publish_role<I: Role + ?Sized>(obj: &Rc<I>) {
    I::with_role_slot(|s| s.publish_once(obj));
}

/// [`publish_role`] in passing: records `obj` as its interface `I` and hands it back, for the
/// point where a typed object is about to be stored as an opaque handle.
pub fn published<I: Role + ?Sized>(obj: Rc<I>) -> Rc<I> {
    publish_role(&obj);
    obj
}

/// Records `obj` as the `I` behind `handle`, an object that stands for it (a wrapper, or a part of
/// it that is handed out on its own).
pub fn publish_role_as<I: Role + ?Sized, H: ?Sized>(handle: &Rc<H>, obj: &Rc<I>) {
    let identity: *const () = Rc::as_ptr(handle).cast();
    I::with_role_slot(|s| {
        if s.get_at(identity).is_none() {
            s.publish_as(identity, obj);
        }
    });
}

/// Makes `obj` the `I` behind `identity`, replacing an earlier publication; `None` withdraws it.
pub fn set_role_at<I: Role + ?Sized>(identity: *const (), obj: Option<&Rc<I>>) {
    I::with_role_slot(|s| s.set_at(identity, obj));
}

/// The `I` published for the object behind `handle`, or None when nothing published one.
pub fn role_of<I: Role + ?Sized, H: ?Sized>(handle: &Rc<H>) -> Option<Rc<I>> {
    I::with_role_slot(|s| s.get(handle))
}

/// [`role_of`] for a caller that holds a plain reference to the object rather than an `Rc`.
pub fn role_at<I: Role + ?Sized, H: ?Sized>(obj: &H) -> Option<Rc<I>> {
    I::with_role_slot(|s| s.get_at(std::ptr::from_ref(obj).cast()))
}

/// Runs `f` with the thread's slot `key`. A thread that is shutting down may already have dropped
/// the slot while objects it still holds are being dropped; they then see an empty slot, since
/// nothing is published any more.
#[doc(hidden)]
pub fn with_slot<T: ?Sized + 'static, R>(
    key: &'static std::thread::LocalKey<ConcreteSlot<T>>,
    f: impl FnOnce(&ConcreteSlot<T>) -> R,
) -> R {
    let mut f = Some(f);
    match key.try_with(|slot| f.take().map(|f| f(slot))) {
        Ok(Some(r)) => r,
        _ => match f.take() {
            Some(f) => f(&ConcreteSlot::new()),
            None => unreachable!("the slot's closure runs once"),
        },
    }
}

/// Gives interfaces their [`Role`] slot: `crate::role_slot!(dyn OccupantInterface; dyn LotInterface);`
/// in the crate that declares the traits.
#[macro_export]
macro_rules! role_slot {
    (@id $ty:ty = $id:expr) => {
        impl $crate::concrete_slot::Role for $ty {
            const ID: ::core::option::Option<u32> = ::core::option::Option::Some($id);
            fn with_role_slot<R>(f: impl FnOnce(&$crate::concrete_slot::ConcreteSlot<Self>) -> R) -> R {
                ::std::thread_local! {
                    static SLOT: $crate::concrete_slot::ConcreteSlot<$ty> =
                        const { $crate::concrete_slot::ConcreteSlot::new() };
                }
                $crate::concrete_slot::with_slot(&SLOT, f)
            }
        }
    };
    ($($ty:ty);+ $(;)?) => {
        $(impl $crate::concrete_slot::Role for $ty {
            fn with_role_slot<R>(f: impl FnOnce(&$crate::concrete_slot::ConcreteSlot<Self>) -> R) -> R {
                ::std::thread_local! {
                    static SLOT: $crate::concrete_slot::ConcreteSlot<$ty> =
                        const { $crate::concrete_slot::ConcreteSlot::new() };
                }
                $crate::concrete_slot::with_slot(&SLOT, f)
            }
        })+
    };
}

impl<T: ?Sized> Default for ConcreteSlot<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    trait Named {
        fn name(&self) -> &'static str;
    }
    struct Thing(u8);
    impl Named for Thing {
        fn name(&self) -> &'static str {
            "thing"
        }
    }

    /// An object that a thread still holds when it ends may ask a role slot while it is dropped,
    /// after the thread has dropped the slot itself: the lookup answers nothing instead of
    /// failing.
    #[test]
    fn a_lookup_during_thread_shutdown_answers_nothing() {
        trait Late {}
        crate::role_slot!(dyn Late);
        struct Holder;
        impl Drop for Holder {
            fn drop(&mut self) {
                assert!(role_at::<dyn Late, Holder>(self).is_none());
            }
        }
        thread_local! {
            static HELD: Holder = const { Holder };
        }
        std::thread::spawn(|| {
            // The holder is registered first, so the thread drops it last.
            HELD.with(|_| ());
            assert!(role_at::<dyn Late, u8>(&0).is_none());
        })
        .join()
        .expect("the thread ends without a failed drop");
    }

    /// A withdrawn publication answers nothing, and a later publication for the same identity
    /// is found again.
    #[test]
    fn a_withdrawn_publication_is_gone_until_published_again() {
        let slot = ConcreteSlot::<Thing>::new();
        let a = Rc::new(Thing(1));
        let b = Rc::new(Thing(2));
        let id: *const () = Rc::as_ptr(&a).cast();
        slot.set_at(id, Some(&b));
        assert!(Rc::ptr_eq(&slot.get_at(id).expect("published"), &b));
        slot.set_at(id, None);
        assert!(slot.get_at(id).is_none());
        for _ in 0..40 {
            slot.set_at(id, Some(&b));
            slot.set_at(id, None);
        }
        assert!(slot.state.borrow().entries.len() <= MIN_SWEEP * 2, "withdrawn entries are swept");
        slot.set_at(id, Some(&a));
        assert!(Rc::ptr_eq(&slot.get_at(id).expect("published again"), &a));
    }

    /// A published object comes back as the same `Rc` from an interface handle to it; an object
    /// that was never published, or one that has been dropped, does not.
    #[test]
    fn finds_the_published_object_by_identity() {
        let slot = ConcreteSlot::<Thing>::new();
        let a = Rc::new(Thing(1));
        let b = Rc::new(Thing(2));
        slot.publish(&a);
        let face: Rc<dyn Named> = a.clone();
        assert_eq!(face.name(), "thing");
        let got = slot.get(&face).expect("published");
        assert!(Rc::ptr_eq(&got, &a));
        assert_eq!(got.0, 1);
        let other: Rc<dyn Named> = b;
        assert!(slot.get(&other).is_none());
        drop((got, face));
        let weak = Rc::downgrade(&a);
        drop(a);
        assert!(weak.upgrade().is_none());
        assert!(slot.state.borrow().entries.iter().all(|(_, w)| w.upgrade().is_none()));
    }

    /// A wrapper can stand for the object it embeds: asking with the wrapper gives the inner object.
    #[test]
    fn a_wrapper_identity_gives_the_embedded_object() {
        struct Wrapper {
            inner: Rc<Thing>,
        }
        let slot = ConcreteSlot::<Thing>::new();
        let w = Rc::new(Wrapper { inner: Rc::new(Thing(7)) });
        slot.publish(&w.inner);
        slot.publish_as(Rc::as_ptr(&w).cast(), &w.inner);
        assert!(Rc::ptr_eq(&slot.get(&w).expect("wrapper"), &w.inner));
        assert!(Rc::ptr_eq(&slot.get(&w.inner).expect("inner"), &w.inner));
    }

    crate::concrete_slot!(Thing);

    /// The macro's slot finds a published object from an interface handle and from a plain
    /// reference, and nothing for an object that was never published.
    #[test]
    fn the_macro_slot_finds_what_was_published() {
        let a = Rc::new(Thing(3));
        Thing::publish_concrete(&a);
        let face: Rc<dyn Named> = a.clone();
        assert!(Rc::ptr_eq(&Thing::concrete(&face).expect("by handle"), &a));
        assert!(Rc::ptr_eq(&Thing::concrete_of(&*face).expect("by reference"), &a));
        assert!(Thing::concrete(&Rc::new(Thing(4))).is_none());
    }

    /// Dropped objects are swept once the slot has grown, so a long run of short-lived objects
    /// does not pile up; the live ones stay findable through every sweep.
    #[test]
    fn dead_entries_are_swept_as_the_slot_grows() {
        let slot = ConcreteSlot::<Thing>::new();
        let keep = Rc::new(Thing(9));
        slot.publish(&keep);
        for i in 0..200u8 {
            slot.publish(&Rc::new(Thing(i)));
        }
        assert!(slot.state.borrow().entries.len() <= 2 * MIN_SWEEP, "dead entries were not swept");
        assert!(Rc::ptr_eq(&slot.get(&keep).expect("kept"), &keep));
        assert!(Rc::ptr_eq(&slot.get_at(Rc::as_ptr(&keep).cast()).expect("by address"), &keep));
    }

    crate::role_slot!(dyn Named);

    /// An interface published for an object is found again from any handle to that object, as
    /// the same `Rc`; an object nobody published has no role, and publishing twice records once.
    #[test]
    fn a_published_role_is_found_from_an_opaque_handle() {
        trait Opaque {}
        impl Opaque for Thing {}
        let a = Rc::new(Thing(5));
        let named: Rc<dyn Named> = a.clone();
        publish_role(&named);
        publish_role(&named);
        let opaque: Rc<dyn Opaque> = a.clone();
        let got = role_of::<dyn Named, _>(&opaque).expect("published");
        assert!(Rc::ptr_eq(&got, &named));
        let entries = <dyn Named>::with_role_slot(|s| s.state.borrow().entries.len());
        assert_eq!(entries, 1, "the second publication added nothing");
        let stranger: Rc<dyn Opaque> = Rc::new(Thing(6));
        assert!(role_of::<dyn Named, _>(&stranger).is_none());
    }

    /// A role published under another object's identity answers for that object.
    #[test]
    fn a_role_can_stand_behind_a_wrapper() {
        struct Wrapper;
        let w = Rc::new(Wrapper);
        let inner: Rc<dyn Named> = Rc::new(Thing(8));
        publish_role_as(&w, &inner);
        assert!(Rc::ptr_eq(&role_of::<dyn Named, _>(&w).expect("wrapper"), &inner));
    }
}
