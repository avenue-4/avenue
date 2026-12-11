//! SingletonT: port of the original game module (sheet R3-O0-10).
//!
//! `SingletonT<T>` keeps `GetInstance()::spInstance`, a function-local static per `T`. In the
//! port each `T` names its slot through [`Singleton`].

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Weak;
use std::thread::LocalKey;

/// Each implementing type supplies its own static instance slot for the singleton.
pub trait Singleton: 'static {
    fn instance_slot() -> &'static LocalKey<RefCell<Option<Weak<Self>>>>;
}

/// SingletonT<T>: only the vtable and the static instance pointer.
pub struct SingletonT<T: Singleton> {
    _t: PhantomData<T>,
}

impl<T: Singleton> Default for SingletonT<T> {
    fn default() -> Self {
        Self { _t: PhantomData }
    }
}

impl<T: Singleton> SingletonT<T> {
    /// Dropping the singleton resets its vtable, clears the static instance slot, and then frees the allocation via the deleting-destructor path.
    /// The memory itself is owned by the `Rc`.
    pub fn drop_d0(&self) {
        T::instance_slot().with(|s| *s.borrow_mut() = None);
    }
}

impl<T: Singleton> Drop for SingletonT<T> {
    fn drop(&mut self) {
        self.drop_d0();
    }
}
