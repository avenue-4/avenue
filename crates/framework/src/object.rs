//! Shared objects and the interfaces they can be found as.
//!
//! Every shared game object lives in an `Rc` and implements [`Object`]. Some objects travel
//! without their type: the payload of a message, the value held by a variant, an entry of a
//! generic list, the object a class factory makes from a class ID. Such a handle is a [`DynObj`].
//! The code that later needs one of the object's interfaces asks for it by type ([`role`], or
//! `handle.role::<dyn IFoo>()` through [`RoleLookup`]); the answer is the very `Rc` the object
//! hands out for that interface, so nothing is cast.
//!
//! A class lists the interfaces it can be found as with [`interfaces!`](crate::interfaces) inside
//! its `impl Object` block. A class that is created where its type is not known to the caller (a
//! class factory) can instead publish every interface when it is born: it implements [`Roles`]
//! with [`roles!`](crate::roles) and its factory hands the object out through [`born`].
use std::any::{Any, TypeId};
use std::rc::Rc;

use crate::concrete_slot::Role;
use crate::refcount;

/// A shared object whose concrete type the holder does not know.
pub type DynObj = Rc<dyn Object>;

/// The base of every shared game object.
///
/// The object lives in an `Rc`: cloning it takes a reference and dropping it releases one. Both
/// hooks have defaults, so a class with nothing to list is `impl Object for Foo {}`.
pub trait Object: Any {
    /// Brings the role slot of the interface type `want` up to date for `handle`, the `Rc` the
    /// caller holds: the object this class hands out for that interface is published as the role
    /// of `handle`, or the publication is withdrawn when the class has none at the moment.
    /// Returns false when the class does not list the interface, which leaves the slot alone.
    /// Written by [`interfaces!`](crate::interfaces); [`role`] calls it.
    #[doc(hidden)]
    fn sync_role(self: Rc<Self>, _handle: *const (), _want: TypeId) -> bool {
        false
    }
    /// The class's own reference count, for the classes whose count is behaviour (see
    /// [`refcount`]). Written by [`count_op!`](crate::count_op) or the counted form of
    /// [`interfaces!`](crate::interfaces); callers go through [`refcount::add_ref`],
    /// [`refcount::release`] and [`refcount::get`]. The default is a class whose count is the
    /// `Rc`: it answers 1 and tells the caller the class keeps no count ([`refcount::uncounted`]).
    #[doc(hidden)]
    fn count_op(&self, _op: refcount::Op) -> u32 {
        refcount::uncounted()
    }
    /// The object that stands for the interface data names by number: a resource type, a class
    /// registry request, a script or a save. Typed code asks [`role`] instead. Written by
    /// [`interfaces!`](crate::interfaces) from the [`InterfaceId`] of each listed interface and
    /// its `id N => ..` arms.
    #[doc(hidden)]
    fn by_id(self: Rc<Self>, _id: u32) -> Option<DynObj> {
        None
    }
    /// The `Rc` a box made by a class registry's boxed factory holds (only the registry's own
    /// wrapper answers; [`shared_rc`](crate::class_registry::shared_rc) asks it).
    #[doc(hidden)]
    fn shared_rc_inside(&self) -> Option<Rc<dyn Object>> {
        None
    }
    /// The interface IDs [`by_id`](Object::by_id) answers, in the order the class lists them
    /// (written by [`interfaces!`](crate::interfaces)).
    fn interface_ids() -> &'static [u32]
    where
        Self: Sized,
    {
        &[]
    }
}

crate::role_slot!(dyn Object);

/// An interface that data can name by number (a resource type, a class registry request, a
/// script or a save): its interface ID. Implemented on `dyn IFoo` by
/// [`interface_id!`](crate::interface_id), which also gives the interface its role slot.
pub trait InterfaceId: Role {
    const IID: u32;
}

/// `interface_id!(dyn IFoo = IID_IFOO);`: the number data names `dyn IFoo` by, and its role slot.
/// Several at once: `interface_id!(dyn IFoo = IID_IFOO; dyn IBar = IID_IBAR;)`.
#[macro_export]
macro_rules! interface_id {
    ($(dyn $t:path = $iid:expr);+ $(;)?) => {
        $(impl $crate::object::InterfaceId for dyn $t {
            const IID: u32 = $iid;
        }
        $crate::role_slot!(@id dyn $t = $iid);)+
    };
    ($(struct $t:ty = $iid:expr);+ $(;)?) => {
        $(impl $crate::object::InterfaceId for $t {
            const IID: u32 = $iid;
        }
        $crate::role_slot!(@id $t = $iid);)+
    };
}

/// The interface ID of the base object.
pub const IID_OBJECT: u32 = 1;

impl InterfaceId for dyn Object {
    const IID: u32 = IID_OBJECT;
}

/// The `I` of the object behind `handle`: the class brings the role slot of `I` up to date for
/// this handle, and the slot answers. An object that published its roles when it was made
/// ([`born`]) answers from the slot alone. A class that answers its interfaces in a hand-written
/// [`Object::by_id`] instead of listing them is asked for the interface's ID, and the object it
/// hands out answers.
pub fn role<I, T>(handle: &Rc<T>) -> Option<Rc<I>>
where
    I: Role + ?Sized,
    T: Object + ?Sized,
{
    match listed_role::<I, T>(handle) {
        Listed::Yes(found) => found,
        Listed::No(Some(published)) => Some(published),
        Listed::No(None) => {
            let found = Rc::clone(handle).by_id(I::ID?)?;
            if std::ptr::addr_eq(Rc::as_ptr(&found), Rc::as_ptr(handle)) {
                // The class answered with the object itself, recorded as `I` ([`answer!`]).
                return crate::concrete_slot::role_of::<I, T>(handle);
            }
            match listed_role::<I, dyn Object>(&found) {
                Listed::Yes(r) | Listed::No(r) => r,
            }
        }
    }
}

/// What a hand-written [`Object::by_id`] hands out for one interface: the object, recorded as
/// that interface so [`role`] gives it back typed. `framework::answer!(dyn IFoo, rc)` takes an
/// `Rc<dyn IFoo>` (or anything that coerces to one); `framework::answer!(Foo, rc)` an object of
/// the class `Foo`, for a class asked for by its own type.
#[macro_export]
macro_rules! answer {
    (dyn $i:path, $e:expr) => {{
        let obj = $e;
        let face: ::std::rc::Rc<dyn $i> = obj.clone();
        $crate::concrete_slot::publish_role(&face);
        obj as $crate::object::DynObj
    }};
    ($t:ty, $e:expr) => {{
        let r = $e;
        let r: ::std::rc::Rc<$t> = r;
        $crate::concrete_slot::publish_role(&r);
        r as $crate::object::DynObj
    }};
}

/// What [`listed_role`] learnt: the class lists the interface (and what it hands out), or it
/// does not (and what was published for the handle).
enum Listed<I: ?Sized> {
    Yes(Option<Rc<I>>),
    No(Option<Rc<I>>),
}

fn listed_role<I, T>(handle: &Rc<T>) -> Listed<I>
where
    I: Role + ?Sized,
    T: Object + ?Sized,
{
    let identity: *const () = Rc::as_ptr(handle).cast();
    let earlier = crate::concrete_slot::role_of::<I, T>(handle);
    if !Rc::clone(handle).sync_role(identity, TypeId::of::<I>()) {
        return Listed::No(earlier);
    }
    let found = crate::concrete_slot::role_of::<I, T>(handle);
    // A role played by another object (a member, a wrapped object) may outlive this handle,
    // so the lookup leaves the slot as it was: what the object's creator published for it
    // stays, and nothing new stays behind under an address that can be reused.
    if found.as_ref().is_some_and(|f| !std::ptr::addr_eq(Rc::as_ptr(f), identity)) {
        crate::concrete_slot::set_role_at::<I>(identity, earlier.as_ref());
    }
    Listed::Yes(found)
}

/// The `I` of the object that stands for the interface ID `id` behind `handle`: for numbers that
/// name an interface without being its [`InterfaceId`] (a class ID data uses as an interface ID).
pub fn role_by_id<I, T>(handle: &Rc<T>, id: u32) -> Option<Rc<I>>
where
    I: Role + ?Sized,
    T: Object + ?Sized,
{
    Rc::clone(handle).by_id(id).and_then(|found| role::<I, dyn Object>(&found))
}

/// `handle.role::<dyn IFoo>()`: [`role`] as a method of any `Rc` to an [`Object`].
pub trait RoleLookup {
    /// The object behind this handle as `I`, when its class hands one out.
    fn role<I: Role + ?Sized>(&self) -> Option<Rc<I>>;
    /// The object behind this handle for the interface data names by number ([`Object::by_id`]).
    fn find_id(&self, id: u32) -> Option<DynObj>;
}

impl<T: Object + ?Sized> RoleLookup for Rc<T> {
    fn role<I: Role + ?Sized>(&self) -> Option<Rc<I>> {
        role::<I, T>(self)
    }
    fn find_id(&self, id: u32) -> Option<DynObj> {
        Rc::clone(self).by_id(id)
    }
}

/// A class that publishes, when an object of it is created, every interface the object can later
/// be found as from an opaque handle. Written by [`roles!`](crate::roles).
pub trait Roles: 'static {
    /// Records `self` in the role slot of each of its interfaces.
    fn publish_roles(self: &Rc<Self>);
}

/// Publishes the roles of a newly created object and hands it back: what a class factory wraps
/// around its constructor.
pub fn born<T: Roles>(obj: Rc<T>) -> Rc<T> {
    obj.publish_roles();
    obj
}

/// What an arm of [`interfaces!`](crate::interfaces) or [`roles!`](crate::roles) gives as the
/// object of interface `I`: `Rc<I>` or `Option<Rc<I>>`.
#[doc(hidden)]
pub trait IntoRole<I: ?Sized> {
    fn into_role(self) -> Option<Rc<I>>;
}

impl<I: ?Sized> IntoRole<I> for Rc<I> {
    fn into_role(self) -> Option<Rc<I>> {
        Some(self)
    }
}

impl<I: ?Sized> IntoRole<I> for Option<Rc<I>> {
    fn into_role(self) -> Option<Rc<I>> {
        self
    }
}

/// An object asked for its own class as a role: [`interfaces!`] answers it when the class has a
/// role slot ([`OwnRoleSet`]), and declines otherwise ([`OwnRoleNone`]). The choice is made at
/// compile time by method lookup: `(&OwnRole(&rc)).publish_own(..)` finds the [`OwnRoleSet`]
/// method when `S: Role`, and the [`OwnRoleNone`] one one reference further out otherwise.
#[doc(hidden)]
pub struct OwnRole<'a, S: ?Sized>(pub &'a Rc<S>);

/// The class has a role slot: the object is published as its own class.
#[doc(hidden)]
pub trait OwnRoleSet {
    fn publish_own(&self, handle: *const ()) -> bool;
}

impl<S: Role> OwnRoleSet for OwnRole<'_, S> {
    fn publish_own(&self, handle: *const ()) -> bool {
        crate::concrete_slot::set_role_at::<S>(handle, Some(self.0));
        true
    }
}

/// The class has no role slot: nothing can ask for it, so nothing is published.
#[doc(hidden)]
pub trait OwnRoleNone {
    fn publish_own(&self, _handle: *const ()) -> bool {
        false
    }
}

impl<S: ?Sized> OwnRoleNone for &OwnRole<'_, S> {}

/// Calls a `=> |o| expr` arm with the object (gives the closure its parameter type).
#[doc(hidden)]
pub fn role_arm<S: ?Sized, R>(s: &S, f: impl FnOnce(&S) -> R) -> R {
    f(s)
}

/// Calls a `_ id => |o, id| expr` arm with the object and the interface ID asked for.
#[doc(hidden)]
pub fn id_arm<S: ?Sized, R>(s: &S, id: u32, f: impl FnOnce(&S, u32) -> R) -> R {
    f(s, id)
}

/// The object a `_ => |o| expr` arm of [`interfaces!`](crate::interfaces) hands every interface
/// it does not list to: an `Rc` to an [`Object`] or an `Option` of one.
#[doc(hidden)]
pub trait IntoDelegate {
    fn into_delegate(self) -> Option<DynObj>;
}

impl IntoDelegate for DynObj {
    fn into_delegate(self) -> Option<DynObj> {
        Some(self)
    }
}

impl IntoDelegate for Option<DynObj> {
    fn into_delegate(self) -> Option<DynObj> {
        self
    }
}

/// What an `id N => |o| expr` arm of [`interfaces!`](crate::interfaces) gives: the object, or none.
#[doc(hidden)]
pub trait IntoFound {
    fn into_found(self) -> Option<DynObj>;
}

impl IntoFound for DynObj {
    fn into_found(self) -> Option<DynObj> {
        Some(self)
    }
}

impl IntoFound for Option<DynObj> {
    fn into_found(self) -> Option<DynObj> {
        self
    }
}

/// Implements [`Roles`] for a class: the interfaces an object of it can be found as.
///
/// ```ignore
/// framework::roles! { SC4Foo {
///     dyn ISC4Foo,                                  // the object itself as `Rc<dyn ISC4Foo>`
///     dyn IGZMessageTarget2 => |o| o.target.clone(), // a member that stands for the object
///     concrete,                                     // `SC4Foo::concrete(&handle)` (needs `concrete_slot!`)
/// } }
/// ```
///
/// A `=> |o| expr` arm gets `&Rc<Self>` and returns `Rc<dyn I>` or `Option<Rc<dyn I>>`; what it
/// returns is published under the identity of the object.
#[macro_export]
macro_rules! roles {
    ($ty:ty { $($arms:tt)* }) => {
        impl $crate::object::Roles for $ty {
            fn publish_roles(self: &::std::rc::Rc<Self>) {
                $crate::roles!(@arm self $($arms)*);
            }
        }
    };
    (@arm $s:ident) => {};
    (@arm $s:ident concrete $(, $($rest:tt)*)?) => {
        <Self>::publish_concrete($s);
        $crate::roles!(@arm $s $($($rest)*)?);
    };
    (@arm $s:ident dyn $i:path => $e:expr $(, $($rest:tt)*)?) => {
        if let ::core::option::Option::Some(face) =
            <_ as $crate::object::IntoRole<dyn $i>>::into_role($crate::object::role_arm($s, $e))
        {
            $crate::concrete_slot::publish_role_as::<dyn $i, _>($s, &face);
        }
        $crate::roles!(@arm $s $($($rest)*)?);
    };
    (@arm $s:ident dyn $i:path $(, $($rest:tt)*)?) => {
        $crate::concrete_slot::publish_role::<dyn $i>(&($s.clone() as ::std::rc::Rc<dyn $i>));
        $crate::roles!(@arm $s $($($rest)*)?);
    };
}

/// The body of a class's `impl Object` block: the interfaces an object of the class can be found
/// as, in the order they are checked, and, when its count is behaviour, its
/// [`RefCount`](crate::refcount::RefCount) field and last-release action.
///
/// ```ignore
/// impl Object for SC4Foo {
///     framework::interfaces! { SC4Foo {
///         dyn ISC4Foo,                                                   // the object itself
///         dyn IGZMessageTarget2 => |o| o.target.clone() as Rc<dyn IGZMessageTarget2>, // a member
///         struct SC4Foo,                                                 // the concrete class
///         id CLSID_SC4_FOO => |o| o.clone() as DynObj,                  // a number data uses
///         _ => |o| o.base.clone() as DynObj,                             // anything else: a base
///     } }
/// }
/// impl Object for SC4Bar {
///     // The last release runs Shutdown.
///     framework::interfaces! { SC4Bar [ref_count => |o| ISC4Bar::shutdown(o)] { dyn ISC4Bar } }
/// }
/// ```
///
/// A plain arm `dyn I` is `self as Rc<dyn I>` (a missing `impl I for Foo` is a compile error);
/// `dyn I => |o| expr` is a closure over `&Rc<Self>` returning `Rc<dyn I>` or `Option<Rc<dyn I>>`;
/// `struct T` / `struct T => |o| expr` is the concrete type `T`. Each of these is also found by
/// its [`InterfaceId`] ([`Object::by_id`]). `id N => |o| expr` answers only the number `N` (a
/// class ID data uses as an interface ID) with a [`DynObj`] or `Option<DynObj>`. A last
/// `_ => |o| expr` hands every other interface to a member or base (a [`DynObj`] or
/// `Option<DynObj>`). A class whose interface IDs are data (a generic handle that answers the IDs
/// it was made with) ends instead with `_ id => |o, id| expr`, which answers [`Object::by_id`]
/// only, with a [`DynObj`] or `Option<DynObj>`. A counted form (`[field ..]`) compiles only for a class of
/// [`COUNTED_CLASSES`](crate::refcount::COUNTED_CLASSES). A class whose [`Object::by_id`] is
/// written by hand (its ID checks depend on its state) lists the interfaces it plays with
/// `interfaces! { roles Foo { dyn Foo, struct Foo } }`, which writes only the role
/// lookup.
#[macro_export]
macro_rules! interfaces {
    ($ty:ty [$field:ident signed => $last:expr] { $($arms:tt)* }) => {
        $crate::interfaces! { $ty { $($arms)* } }
        $crate::interfaces!(@count $ty, $field, release_signed, $last);
    };
    ($ty:ty [$field:ident => $last:expr] { $($arms:tt)* }) => {
        $crate::interfaces! { $ty { $($arms)* } }
        $crate::interfaces!(@count $ty, $field, release, $last);
    };
    ($ty:ty [$field:ident] { $($arms:tt)* }) => {
        $crate::interfaces! { $ty { $($arms)* } }
        $crate::interfaces!(@count $ty, $field, release, |_o| ());
    };
    (roles $ty:ty { $($arms:tt)* }) => {
        fn sync_role(self: ::std::rc::Rc<Self>, handle: *const (), want: ::std::any::TypeId) -> bool {
            let _: &$ty = &*self;
            if want == ::std::any::TypeId::of::<Self>() {
                #[allow(unused_imports, reason = "only one of the two traits applies to a given type")]
                use $crate::object::{OwnRoleNone as _, OwnRoleSet as _};
                return (&$crate::object::OwnRole(&self)).publish_own(handle);
            }
            $crate::interfaces!(@role self handle want $($arms)*)
        }
    };
    ($ty:ty { $($arms:tt)* }) => {
        fn sync_role(self: ::std::rc::Rc<Self>, handle: *const (), want: ::std::any::TypeId) -> bool {
            let _: &$ty = &*self;
            if want == ::std::any::TypeId::of::<Self>() {
                #[allow(unused_imports, reason = "only one of the two traits applies to a given type")]
                use $crate::object::{OwnRoleNone as _, OwnRoleSet as _};
                return (&$crate::object::OwnRole(&self)).publish_own(handle);
            }
            $crate::interfaces!(@role self handle want $($arms)*)
        }
        fn by_id(self: ::std::rc::Rc<Self>, id: u32) -> ::core::option::Option<$crate::object::DynObj> {
            $crate::interfaces!(@id self id $($arms)*)
        }
        fn interface_ids() -> &'static [u32] where Self: Sized {
            $crate::interfaces!(@ids [] $($arms)*)
        }
    };
    // `interface_ids`: the IDs of the listed interfaces and of the `id N` arms, in order.
    (@ids [$($acc:expr),*]) => { &[$($acc),*] };
    (@ids [$($acc:expr),*] id $id:expr => $e:expr $(, $($rest:tt)*)?) => {
        $crate::interfaces!(@ids [$($acc,)* $id] $($($rest)*)?)
    };
    (@ids [$($acc:expr),*] _ => $e:expr $(,)?) => { &[$($acc),*] };
    (@ids [$($acc:expr),*] _ id => $e:expr $(,)?) => { &[$($acc),*] };
    (@ids [$($acc:expr),*] struct $t:ty $(=> $e:expr)? $(, $($rest:tt)*)?) => {
        $crate::interfaces!(@ids [$($acc,)* <$t as $crate::object::InterfaceId>::IID] $($($rest)*)?)
    };
    (@ids [$($acc:expr),*] dyn $i:path $(=> $e:expr)? $(, $($rest:tt)*)?) => {
        $crate::interfaces!(@ids [$($acc,)* <dyn $i as $crate::object::InterfaceId>::IID] $($($rest)*)?)
    };
    (@count $ty:ty, $field:ident, $rel:ident, $last:expr) => {
        fn count_op(&self, op: $crate::refcount::Op) -> u32 {
            const _: () = ::core::assert!(
                $crate::refcount::is_counted_class(::core::stringify!($ty)),
                "interfaces!: a counted release only for the classes of framework::refcount::COUNTED_CLASSES"
            );
            match op {
                $crate::refcount::Op::AddRef => self.$field.add_ref(),
                $crate::refcount::Op::Release => self.$field.$rel(|| {
                    let _ = $crate::object::role_arm(self, $last);
                }),
                $crate::refcount::Op::Get => self.$field.get(),
            }
        }
    };
    // `sync_role`: the arm of the interface type asked for sets that interface's role slot.
    (@role $s:ident $h:ident $w:ident) => { false };
    (@role $s:ident $h:ident $w:ident _ => $e:expr $(,)?) => {
        match <_ as $crate::object::IntoDelegate>::into_delegate($crate::object::role_arm(&$s, $e)) {
            ::core::option::Option::Some(d) => d.sync_role($h, $w),
            ::core::option::Option::None => false,
        }
    };
    (@role $s:ident $h:ident $w:ident _ id => $e:expr $(,)?) => { false };
    (@role $s:ident $h:ident $w:ident id $id:expr => $e:expr $(, $($rest:tt)*)?) => {{
        $crate::interfaces!(@role $s $h $w $($($rest)*)?)
    }};
    (@role $s:ident $h:ident $w:ident struct $t:ty => $e:expr $(, $($rest:tt)*)?) => {{
        if $w == ::std::any::TypeId::of::<$t>() {
            let role = <_ as $crate::object::IntoRole<$t>>::into_role($crate::object::role_arm(&$s, $e));
            $crate::concrete_slot::set_role_at::<$t>($h, role.as_ref());
            return true;
        }
        $crate::interfaces!(@role $s $h $w $($($rest)*)?)
    }};
    (@role $s:ident $h:ident $w:ident struct $t:ty $(, $($rest:tt)*)?) => {{
        if $w == ::std::any::TypeId::of::<$t>() {
            let rc: ::std::rc::Rc<$t> = $s;
            $crate::concrete_slot::set_role_at::<$t>($h, ::core::option::Option::Some(&rc));
            return true;
        }
        $crate::interfaces!(@role $s $h $w $($($rest)*)?)
    }};
    (@role $s:ident $h:ident $w:ident dyn $i:path => $e:expr $(, $($rest:tt)*)?) => {{
        if $w == ::std::any::TypeId::of::<dyn $i>() {
            let role = <_ as $crate::object::IntoRole<dyn $i>>::into_role($crate::object::role_arm(&$s, $e));
            $crate::concrete_slot::set_role_at::<dyn $i>($h, role.as_ref());
            return true;
        }
        $crate::interfaces!(@role $s $h $w $($($rest)*)?)
    }};
    (@role $s:ident $h:ident $w:ident dyn $i:path $(, $($rest:tt)*)?) => {{
        if $w == ::std::any::TypeId::of::<dyn $i>() {
            let rc: ::std::rc::Rc<dyn $i> = $s;
            $crate::concrete_slot::set_role_at::<dyn $i>($h, ::core::option::Option::Some(&rc));
            return true;
        }
        $crate::interfaces!(@role $s $h $w $($($rest)*)?)
    }};
    // `by_id`: the arm whose interface ID is asked for. A listed interface answers with the
    // object itself (asking it for the interface type then gives what the arm gives).
    (@id $s:ident $n:ident) => { ::core::option::Option::None };
    (@id $s:ident $n:ident _ => $e:expr $(,)?) => {
        <_ as $crate::object::IntoDelegate>::into_delegate($crate::object::role_arm(&$s, $e))
            .and_then(|d| d.by_id($n))
    };
    (@id $s:ident $n:ident _ id => $e:expr $(,)?) => {
        <_ as $crate::object::IntoFound>::into_found($crate::object::id_arm(&$s, $n, $e))
    };
    (@id $s:ident $n:ident id $id:expr => $e:expr $(, $($rest:tt)*)?) => {{
        if $n == $id {
            return <_ as $crate::object::IntoFound>::into_found($crate::object::role_arm(&$s, $e));
        }
        $crate::interfaces!(@id $s $n $($($rest)*)?)
    }};
    (@id $s:ident $n:ident struct $t:ty => $e:expr $(, $($rest:tt)*)?) => {{
        if $n == <$t as $crate::object::InterfaceId>::IID {
            let found = <_ as $crate::object::IntoRole<$t>>::into_role($crate::object::role_arm(&$s, $e)).is_some();
            return found.then(|| $s as $crate::object::DynObj);
        }
        $crate::interfaces!(@id $s $n $($($rest)*)?)
    }};
    (@id $s:ident $n:ident struct $t:ty $(, $($rest:tt)*)?) => {{
        if $n == <$t as $crate::object::InterfaceId>::IID {
            return ::core::option::Option::Some($s as $crate::object::DynObj);
        }
        $crate::interfaces!(@id $s $n $($($rest)*)?)
    }};
    (@id $s:ident $n:ident dyn $i:path => $e:expr $(, $($rest:tt)*)?) => {{
        if $n == <dyn $i as $crate::object::InterfaceId>::IID {
            let found = <_ as $crate::object::IntoRole<dyn $i>>::into_role($crate::object::role_arm(&$s, $e)).is_some();
            return found.then(|| $s as $crate::object::DynObj);
        }
        $crate::interfaces!(@id $s $n $($($rest)*)?)
    }};
    (@id $s:ident $n:ident dyn $i:path $(, $($rest:tt)*)?) => {{
        if $n == <dyn $i as $crate::object::InterfaceId>::IID {
            return ::core::option::Option::Some($s as $crate::object::DynObj);
        }
        $crate::interfaces!(@id $s $n $($($rest)*)?)
    }};
}

/// The [`Object::count_op`] of a class whose count is behaviour, over its
/// [`RefCount`](crate::refcount::RefCount) field, for an `impl Object` block that lists its
/// interfaces by hand.
///
/// ```ignore
/// framework::count_op!(ref_count);                                 // no last-release action
/// framework::count_op!(ref_count => |o| ISC4Foo::shutdown(o));     // last release: Shutdown
/// framework::count_op!(ref_count signed => |o| ISC4Foo::shutdown(o)); // signed comparison
/// ```
///
/// The `=> |o| expr` closure gets `&Self`; its result is discarded.
#[macro_export]
macro_rules! count_op {
    ($field:ident) => {
        $crate::count_op!($field => |_o| ());
    };
    ($field:ident signed => $last:expr) => {
        $crate::count_op!(@ $field release_signed $last);
    };
    ($field:ident => $last:expr) => {
        $crate::count_op!(@ $field release $last);
    };
    (@ $field:ident $rel:ident $last:expr) => {
        fn count_op(&self, op: $crate::refcount::Op) -> u32 {
            match op {
                $crate::refcount::Op::AddRef => self.$field.add_ref(),
                $crate::refcount::Op::Release => self.$field.$rel(|| {
                    let _ = $crate::object::role_arm(self, $last);
                }),
                $crate::refcount::Op::Get => self.$field.get(),
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::concrete_slot::role_of;

    trait Named {
        fn name(&self) -> &'static str;
    }
    trait Sized2 {
        fn size(&self) -> u32;
    }
    crate::interface_id!(dyn Named = 0x7e57_0101; dyn Sized2 = 0x7e57_0102);

    struct Thing {
        size: Rc<Size>,
    }
    struct Size(u32);
    impl Named for Thing {
        fn name(&self) -> &'static str {
            "thing"
        }
    }
    impl Sized2 for Size {
        fn size(&self) -> u32 {
            self.0
        }
    }
    impl Object for Thing {}
    crate::concrete_slot!(Thing);
    crate::roles! { Thing { dyn Named, dyn Sized2 => |o| o.size.clone() as Rc<dyn Sized2>, concrete } }

    /// A born object is found again from an opaque handle as each interface its class lists,
    /// including a member that stands for it, and as its concrete type.
    #[test]
    fn a_born_object_answers_every_listed_role() {
        let t = born(Rc::new(Thing { size: Rc::new(Size(7)) }));
        let handle: DynObj = t.clone();
        assert_eq!(role_of::<dyn Named, _>(&handle).expect("named").name(), "thing");
        assert_eq!(role_of::<dyn Sized2, _>(&handle).expect("sized").size(), 7);
        assert!(Rc::ptr_eq(&Thing::concrete(&handle).expect("concrete"), &t));
        let stranger: DynObj = Rc::new(Thing { size: Rc::new(Size(1)) });
        assert!(role_of::<dyn Named, _>(&stranger).is_none(), "never born: no role");
    }

    struct Listed {
        inner: Rc<Inner>,
    }
    struct Inner;
    impl Named for Listed {
        fn name(&self) -> &'static str {
            "listed"
        }
    }
    impl Sized2 for Inner {
        fn size(&self) -> u32 {
            3
        }
    }
    impl Object for Inner {
        crate::interfaces! { Inner { dyn Sized2 } }
    }
    impl Object for Listed {
        crate::interfaces! { Listed {
            dyn Named,
            _ => |o| o.inner.clone() as DynObj,
        } }
    }

    trait Part {
        fn part(&self) -> u32;
    }
    crate::interface_id!(dyn Part = 0x7e57_0103);
    impl Part for Size {
        fn part(&self) -> u32 {
            self.0
        }
    }
    struct Whole {
        part: Rc<Size>,
    }
    impl Object for Whole {
        crate::interfaces! { Whole {
            dyn Part => |o| o.part.clone() as Rc<dyn Part>,
        } }
    }

    /// Asking an object for a role that one of its members plays leaves an earlier publication of
    /// that member under the object's identity in place, and adds none where there was none.
    #[test]
    fn asking_for_a_members_role_keeps_what_was_published_for_the_object() {
        let published = Rc::new(Whole { part: Rc::new(Size(3)) });
        crate::concrete_slot::publish_role_as::<dyn Part, _>(&published, &(published.part.clone() as Rc<dyn Part>));
        assert_eq!(role::<dyn Part, _>(&published).expect("the member").part(), 3);
        assert_eq!(role_of::<dyn Part, _>(&published).expect("still published").part(), 3);

        let plain = Rc::new(Whole { part: Rc::new(Size(4)) });
        assert_eq!(role::<dyn Part, _>(&plain).expect("the member").part(), 4);
        assert!(role_of::<dyn Part, _>(&plain).is_none(), "the lookup itself publishes nothing lasting");
    }

    /// A class whose hand-written lookup hands out a member for an interface's ID.
    struct Holder {
        part: Rc<Size>,
    }
    impl Object for Size {
        crate::interfaces! { Size { dyn Part } }
    }
    impl Object for Holder {
        fn by_id(self: Rc<Self>, id: u32) -> Option<DynObj> {
            (id == <dyn Part as InterfaceId>::IID).then(|| self.part.clone() as DynObj)
        }
    }

    /// A class that lists nothing is asked for the interface's ID, and the object it hands out
    /// plays the interface.
    #[test]
    fn an_unlisted_interface_is_found_through_the_object_for_its_id() {
        let h = Rc::new(Holder { part: Rc::new(Size(9)) });
        assert_eq!(role::<dyn Part, _>(&h).expect("the member").part(), 9);
        assert!(role::<dyn Named, _>(&h).is_none(), "no ID: nothing to ask");
    }

    /// A class whose hand-written lookup answers with the object itself, as an interface it
    /// plays only when asked for (a record that is serial only when its flag says so).
    trait Serial: Object {
        fn serial(&self) -> u32;
    }
    crate::interface_id!(dyn Serial = 0x7e57_0109);
    struct SelfAnswer {
        serial: bool,
    }
    impl Serial for SelfAnswer {
        fn serial(&self) -> u32 {
            5
        }
    }
    impl Object for SelfAnswer {
        fn by_id(self: Rc<Self>, id: u32) -> Option<DynObj> {
            (id == <dyn Serial as InterfaceId>::IID && self.serial).then(|| crate::answer!(dyn Serial, self))
        }
    }

    #[test]
    fn an_object_answering_its_id_with_itself_plays_the_interface() {
        let yes: DynObj = Rc::new(SelfAnswer { serial: true });
        assert_eq!(yes.role::<dyn Serial>().expect("itself as Serial").serial(), 5);
        let no: DynObj = Rc::new(SelfAnswer { serial: false });
        assert!(no.role::<dyn Serial>().is_none(), "the lookup declines");
    }

    /// A class that lists its interfaces answers them from any opaque handle, and hands the
    /// interfaces it does not list to its member.
    #[test]
    fn listed_interfaces_are_found_from_an_opaque_handle() {
        let handle: DynObj = Rc::new(Listed { inner: Rc::new(Inner) });
        assert_eq!(handle.role::<dyn Named>().expect("named").name(), "listed");
        assert_eq!(handle.role::<dyn Sized2>().expect("forwarded").size(), 3);
        let plain: DynObj = Rc::new(Inner);
        assert!(plain.role::<dyn Named>().is_none());
    }

    /// A parser hands itself out as an opaque object and its commands ask for it by its class:
    /// an object answers its own class when the class has a role slot, listed or not.
    struct Parser(u32);
    impl Object for Parser {
        crate::interfaces! { Parser { dyn Named } }
    }
    impl Named for Parser {
        fn name(&self) -> &'static str {
            "parser"
        }
    }
    crate::role_slot!(Parser);

    #[test]
    fn an_object_answers_its_own_class() {
        let p = Rc::new(Parser(7));
        let handle: DynObj = p.clone();
        let found = handle.role::<Parser>().expect("its own class");
        assert!(Rc::ptr_eq(&found, &p));
        assert_eq!(found.0, 7);
        let other: DynObj = Rc::new(Listed { inner: Rc::new(Inner) });
        assert!(other.role::<Parser>().is_none(), "another class is not a Parser");
    }
}
