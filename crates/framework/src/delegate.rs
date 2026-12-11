//! Forwarding macros: [`delegate!`](crate::delegate) writes the methods a type passes on to a
//! member or through a type path (what a derived class inherits from its base), and
//! [`gzclsid!`](crate::gzclsid) writes the class-ID method of a class that answers one constant.

/// The class-ID method of a serializable class that answers one constant. Written inside the `impl Serializable` block as the body itself. Doc comments go first and stay on the method:
/// ```ignore
/// framework::gzclsid! {
///     /// Returns the class ID.
///     return CLSID_SC4_FLORA_OCCUPANT
/// }
/// ```
#[macro_export]
macro_rules! gzclsid {
    ($(#[$m:meta])* return $k:expr) => {
        $(#[$m])*
        fn get_gzclsid(&self) -> u32 {
            $k
        }
    };
}

/// Inheritance by forwarding: each listed method calls the same method on a member (the
/// base-class subobject) or through a type path, one line per method.
///
/// ```ignore
/// impl ISC4Occupant for SC4FloraOccupant {
///     framework::delegate! { to self.occ;
///         fn get_type(&self) -> u32;
///         fn set_visibility(&self, v: bool, notify: bool) -> bool;
///     }
///     framework::delegate! { via <SC4Occupant>(&self.occ);   // `<SC4Occupant>::f(&self.occ, ..)`
///         fn get_flags(&self) -> u32;
///     }
///     fn own(&self) {}  // the overrides stay written out
/// }
/// ```
///
/// Attributes (`#[doc]`, `#[inline]`) on a listed method are kept. Methods with generics or a
/// `_` pattern are written out by hand.
#[macro_export]
macro_rules! delegate {
    // `to self.base, hooks self;`: a base method whose virtual calls on itself reach the
    // most-derived object, passed as its first argument (the base keeps no back-pointer).
    (to $target:expr, hooks $hooks:expr; $($(#[$m:meta])* fn $name:ident(&$s:ident $(, $p:ident: $t:ty)* $(,)?) $(-> $r:ty)?;)*) => {
        $($(#[$m])* fn $name(&$s $(, $p: $t)*) $(-> $r)? {
            $target.$name($hooks $(, $p)*)
        })*
    };
    // `to mut self.base;`: the `&mut self` slots of a base subobject (a base whose method writes its fields).
    (to mut $target:expr; $($(#[$m:meta])* fn $name:ident(&mut $s:ident $(, $p:ident: $t:ty)* $(,)?) $(-> $r:ty)?;)*) => {
        $($(#[$m])* fn $name(&mut $s $(, $p: $t)*) $(-> $r)? {
            $target.$name($($p),*)
        })*
    };
    (to $target:expr; $($(#[$m:meta])* fn $name:ident(&$s:ident $(, $p:ident: $t:ty)* $(,)?) $(-> $r:ty)?;)*) => {
        $($(#[$m])* fn $name(&$s $(, $p: $t)*) $(-> $r)? {
            $target.$name($($p),*)
        })*
    };
    (via <$via:ty>($target:expr); $($(#[$m:meta])* fn $name:ident(&$s:ident $(, $p:ident: $t:ty)* $(,)?) $(-> $r:ty)?;)*) => {
        $($(#[$m])* fn $name(&$s $(, $p: $t)*) $(-> $r)? {
            <$via>::$name($target $(, $p)*)
        })*
    };
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    /// A base-class trait: a derived class forwards the `&mut self` method it does not override
    /// to its base field.
    trait Slots {
        fn bump(&mut self, by: u32) -> u32;
        fn get(&self) -> u32;
    }
    #[derive(Default)]
    struct BaseObj(u32);
    impl Slots for BaseObj {
        fn bump(&mut self, by: u32) -> u32 {
            self.0 += by;
            self.0
        }
        fn get(&self) -> u32 {
            self.0
        }
    }
    #[derive(Default)]
    struct DerivedObj {
        base: BaseObj,
    }
    impl Slots for DerivedObj {
        crate::delegate! { to mut self.base;
            fn bump(&mut self, by: u32) -> u32;
        }
        crate::delegate! { to self.base;
            fn get(&self) -> u32;
        }
    }

    #[test]
    fn delegate_forwards_mut_methods_to_the_base() {
        let mut d = DerivedObj::default();
        assert_eq!(d.bump(3), 3);
        assert_eq!(d.bump(2), 5);
        assert_eq!(d.get(), 5);
        assert_eq!(d.base.0, 5, "the base field changed");
    }

    trait Foo {
        fn foo(&self) -> u32;
        fn add(&self, a: u32, b: u32) -> u32;
        fn poke(&self);
    }
    struct Plain;
    impl Foo for Plain {
        fn foo(&self) -> u32 {
            7
        }
        fn add(&self, a: u32, b: u32) -> u32 {
            a + b
        }
        fn poke(&self) {}
    }
    /// Forwarders to a member and through a type path; the override stays its own.
    struct Derived {
        base: Rc<Plain>,
        pokes: Cell<u32>,
    }
    impl Foo for Derived {
        crate::delegate! { to self.base;
            /// forwarded to the base
            fn foo(&self) -> u32;
        }
        crate::delegate! { via <Plain>(&*self.base);
            fn add(&self, a: u32, b: u32,) -> u32;
        }
        fn poke(&self) {
            self.pokes.set(self.pokes.get() + 1);
        }
    }

    #[test]
    fn delegate_forwards_to_member_and_path() {
        let d = Derived { base: Rc::new(Plain), pokes: Cell::new(0) };
        assert_eq!(d.foo(), 7);
        assert_eq!(d.add(2, 3), 5);
        d.poke();
        assert_eq!(d.pokes.get(), 1, "the override stays the derived one");
    }
}
