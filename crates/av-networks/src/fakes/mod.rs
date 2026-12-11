//! Recording fakes for tests (`FakeIFoo`, one per game interface): every call logs one line
//! `label.Method(a,b)` (integers in hex masked to their width, bool `0x0`/`0x1`, float `%.9g`, double
//! `%.17g`, pointers by the name a fake or [`name_ptr`] gave them, else `null` or `ptr`), and the test
//! programs the return values. The interface lookup/AddRef/Release count but stay out of the log (the port
//! swaps `AddRef` and Release for Rc clones) until [`Core::loud`]. Return values: a queue per slot
//! ([`Core::push`]), then a fixed value ([`Core::ret`], 0 by default); a value can be another fake
//! ([`Val::obj`]). A handler ([`Core::on`]) sees the arguments, writes out parameters and changes the
//! return.
//!
//! The per-interface fakes in `generated/` are `tools/sc4fake.py` output, one `recording_fake!` per
//! interface. Built for this crate's tests and, with the `fakes` feature, for the tests of the crates
//! above it (av_sim, av_ui, av_view, avenue enable it as a dev-dependency).
#![allow(
    clippy::all,
    clippy::pedantic,
    missing_docs,
    reason = "test-only support code, kept as the generator expects it"
)]

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

/// The call log of this thread since the last take.
pub fn log_take() -> String {
    THREAD_STATE.with(|tls| std::mem::take(&mut *tls.fakes_log.borrow_mut()))
}

/// The log prints `name` for this address.
pub fn name_ptr(addr: usize, name: &str) {
    THREAD_STATE.with(|tls| {
        let n = &tls.names;
        let mut n = n.borrow_mut();
        match n.iter_mut().find(|(a, _)| *a == addr) {
            Some(e) => e.1 = name.into(),
            None => n.push((addr, name.into())),
        }
    });
}

/// A fake at `addr` was dropped: the address prints as `ptr` again. Without this the allocator
/// decided the log, since the next object at the freed address (a variant, a struct) printed by
/// the dead fake's label. A fake dropped while the thread's locals are torn
/// down (one held by another thread-local) may outlive the table: nothing left to forget then.
pub fn forget_ptr(addr: usize) {
    let _ = THREAD_STATE.try_with(|tls| {
        let n = &tls.names;
        if let Ok(mut n) = n.try_borrow_mut() {
            n.retain(|(a, _)| *a != addr);
        }
    });
}

/// Data address of a reference (thin or fat): what the original passes as the pointer.
pub fn addr<T: ?Sized>(r: &T) -> usize {
    std::ptr::from_ref::<T>(r).cast::<()>() as usize
}

/// The name the log prints for the pointer `a`: the live fake or [`name_ptr`] name at that address,
/// else `null` or `ptr`.
pub fn ptr_name(a: usize) -> String {
    if let Some(n) = THREAD_STATE.with(|tls| {
        let n = &tls.names;
        n.borrow().iter().find(|(x, _)| *x == a).map(|(_, s)| s.clone())
    }) {
        return n;
    }
    if a == 0 { "null".into() } else { "ptr".into() }
}

/// C's `%.Pg` (P significant digits, trailing zeros removed), as the fakes print floats.
pub fn fmt_g(v: f64, p: usize) -> String {
    if v.is_nan() {
        return "nan".into(); // Apple's printf drops the sign of a NaN
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.into();
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let e = format!("{:.*e}", p - 1, v);
    let (mant, exp) = e.split_once('e').unwrap();
    let x: i32 = exp.parse().unwrap();
    let strip = |s: &str| {
        if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() }
    };
    if x < -4 || x >= p as i32 {
        format!("{}e{}{:02}", strip(mant), if x < 0 { '-' } else { '+' }, x.abs())
    } else {
        strip(&format!("{:.*}", (p as i32 - 1 - x) as usize, v))
    }
}

/// A return value: integer (rax), float/double (xmm0) or an object (`Val::obj`).
#[derive(Clone)]
pub enum Val {
    Int(u64),
    F32(f32),
    F64(f64),
    Obj(Rc<dyn Any>),
}

impl Val {
    /// Any `Clone` value, typically another fake as the trait object the method returns:
    /// `Val::obj(date.clone() as Rc<dyn DateInterface>)`.
    pub fn obj<T: Clone + 'static>(v: T) -> Val {
        Val::Obj(Rc::new(v))
    }
    pub fn int(&self) -> u64 {
        match self {
            Val::Int(v) => *v,
            _ => 0,
        }
    }
    pub fn f32(&self) -> f32 {
        match self {
            Val::F32(v) => *v,
            Val::F64(v) => *v as f32,
            _ => 0.0,
        }
    }
    pub fn f64(&self) -> f64 {
        match self {
            Val::F64(v) => *v,
            Val::F32(v) => f64::from(*v),
            _ => 0.0,
        }
    }
    /// The object of `Val::obj`; `None` for 0 (the null the fake returns by default).
    pub fn get<T: Clone + 'static>(&self) -> Option<T> {
        match self {
            Val::Obj(o) => Some(
                o.downcast_ref::<T>()
                    .unwrap_or_else(|| panic!("fake: return value is not a {}", std::any::type_name::<T>()))
                    .clone(),
            ),
            Val::Int(0) => None,
            _ => panic!("fake: return value is not a {}", std::any::type_name::<T>()),
        }
    }
    /// For a return type without a null: the programmed object, or `Default`.
    pub fn get_or_default<T: Clone + Default + 'static>(&self) -> T {
        self.get().unwrap_or_default()
    }
    /// For a return type without a null nor `Default`: the programmed object.
    pub fn need<T: Clone + 'static>(&self, what: &str) -> T {
        self.get().unwrap_or_else(|| panic!("fake: no return value programmed for {what}"))
    }
}

macro_rules! val_int {
    ($($t:ty),*) => { $(impl From<$t> for Val { fn from(v: $t) -> Val { Val::Int(v as u64) } })* };
}
val_int!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, bool);
impl From<f32> for Val {
    fn from(v: f32) -> Val {
        Val::F32(v)
    }
}
impl From<f64> for Val {
    fn from(v: f64) -> Val {
        Val::F64(v)
    }
}

/// A scalar out parameter (`&mut u8` ... `&mut f64`), written from the value's bits.
pub trait Out {
    fn set_bits(&mut self, v: u64);
    fn addr(&self) -> usize;
}
macro_rules! out_int {
    ($($t:ty),*) => { $(impl Out for $t {
        fn set_bits(&mut self, v: u64) { *self = v as $t; }
        fn addr(&self) -> usize { addr(self) }
    })* };
}
out_int!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
impl Out for bool {
    fn set_bits(&mut self, v: u64) {
        *self = v as u8 != 0;
    }
    fn addr(&self) -> usize {
        addr(self)
    }
}
impl Out for f32 {
    fn set_bits(&mut self, v: u64) {
        *self = f32::from_bits(v as u32);
    }
    fn addr(&self) -> usize {
        addr(self)
    }
}
impl Out for f64 {
    fn set_bits(&mut self, v: u64) {
        *self = f64::from_bits(v);
    }
    fn addr(&self) -> usize {
        addr(self)
    }
}

/// One argument as the generated method hands it to [`Core::call`].
pub enum Arg<'a> {
    /// Integer and its width in bytes (the C side's `i1`..`i8`).
    Int(u64, u8),
    Bool(bool),
    F32(f32),
    F64(f64),
    /// A pointer the log names (or prints as `null`/`ptr`).
    Ptr(usize),
    /// A reference to a value the handler can read (`Call::any`).
    Ref(usize, &'a dyn Any),
    Mut(usize, &'a mut dyn Any),
    /// A scalar out parameter (`Call::out`).
    Out(&'a mut dyn Out),
    /// A by-value value the log cannot print (struct, non-scalar enum, a pointer the port passes
    /// by value): prints `?`, as kind `o` of the fake; the handler reads it with `Call::any`.
    Val(&'a dyn Any),
    /// The same for a value that is not `'static` (closures, borrowed types): prints `?`.
    Opaque,
}

impl Arg<'_> {
    fn fmt(&self) -> String {
        match self {
            Arg::Int(v, w) => format!("{:#x}", if *w >= 8 { *v } else { v & ((1u64 << (8 * w)) - 1) }),
            Arg::Bool(b) => format!("{:#x}", u8::from(*b)),
            Arg::F32(f) => fmt_g(f64::from(*f), 9),
            Arg::F64(f) => fmt_g(*f, 17),
            Arg::Ptr(a) | Arg::Ref(a, _) | Arg::Mut(a, _) => ptr_name(*a),
            Arg::Out(o) => ptr_name(o.addr()),
            Arg::Val(_) | Arg::Opaque => "?".into(),
        }
    }
}

/// What a handler sees: the slot, the arguments and the return value so far.
pub struct Call<'a, 'b> {
    pub slot: usize,
    pub args: &'b mut [Arg<'a>],
    pub ret: Val,
}

impl Call<'_, '_> {
    /// Writes the bits of `v` into out parameter `n`.
    pub fn out(&mut self, n: usize, v: u64) {
        match &mut self.args[n] {
            Arg::Out(o) => o.set_bits(v),
            _ => panic!("fake: argument {n} is not an out parameter"),
        }
    }
    /// Integer bits of argument `n`.
    pub fn int(&self, n: usize) -> u64 {
        match &self.args[n] {
            Arg::Int(v, _) => *v,
            Arg::Bool(b) => u64::from(*b),
            Arg::F32(f) => u64::from(f.to_bits()),
            Arg::F64(f) => f.to_bits(),
            Arg::Ptr(a) | Arg::Ref(a, _) | Arg::Mut(a, _) => *a as u64,
            Arg::Out(o) => o.addr() as u64,
            Arg::Val(_) | Arg::Opaque => 0,
        }
    }
    /// The value behind reference argument `n`.
    pub fn any<T: 'static>(&self, n: usize) -> Option<&T> {
        match &self.args[n] {
            Arg::Ref(_, r) | Arg::Val(r) => r.downcast_ref(),
            Arg::Mut(_, r) => r.downcast_ref(),
            _ => None,
        }
    }
    /// The value behind `&mut` argument `n`, to fill an out parameter that is not a scalar.
    pub fn any_mut<T: 'static>(&mut self, n: usize) -> Option<&mut T> {
        match &mut self.args[n] {
            Arg::Mut(_, r) => r.downcast_mut(),
            _ => None,
        }
    }
}

/// Return values of types the generator cannot see through (`tools/sc4fake.py` writes
/// `(&&&&&Ret::<T>::new(v, "cIFoo::Bar")).value()`; every layer is a reference, so none moves): autoref specialization picks, for the concrete
/// `T`, the programmed [`Val::obj`] or `Default` (`T: Clone + Default`), the programmed value
/// (`T: Clone`), `Default` (`T: Default`, nothing can be programmed), or a panic.
/// `RetOpt::<T>` does the same for `Option<T>` with `None` for the null return.
pub mod ret {
    use super::Val;
    use std::marker::PhantomData;

    pub struct Ret<T>(Val, &'static str, PhantomData<T>);
    impl<T> Ret<T> {
        pub fn new(v: Val, what: &'static str) -> Self {
            Ret(v, what, PhantomData)
        }
    }
    pub trait RetCloneDefault<T> {
        fn value(self) -> T;
    }
    impl<T: Clone + Default + 'static> RetCloneDefault<T> for &&&&Ret<T> {
        fn value(self) -> T {
            if let Val::Int(0) = self.0 { T::default() } else { self.0.get::<T>().unwrap_or_default() }
        }
    }
    pub trait RetClone<T> {
        fn value(self) -> T;
    }
    impl<T: Clone + 'static> RetClone<T> for &&&Ret<T> {
        fn value(self) -> T {
            self.0.need::<T>(self.1)
        }
    }
    pub trait RetDefault<T> {
        fn value(self) -> T;
    }
    impl<T: Default> RetDefault<T> for &&Ret<T> {
        fn value(self) -> T {
            T::default()
        }
    }
    pub trait RetNone<T> {
        fn value(self) -> T;
    }
    impl<T> RetNone<T> for &Ret<T> {
        fn value(self) -> T {
            unimplemented!("fake: {} returns a {} (neither Clone nor Default)", self.1, std::any::type_name::<T>())
        }
    }

    pub struct RetOpt<T>(Val, PhantomData<T>);
    impl<T> RetOpt<T> {
        pub fn new(v: Val) -> Self {
            RetOpt(v, PhantomData)
        }
    }
    pub trait RetOptClone<T> {
        fn value(self) -> Option<T>;
    }
    impl<T: Clone + 'static> RetOptClone<T> for &&RetOpt<T> {
        fn value(self) -> Option<T> {
            self.0.get::<T>()
        }
    }
    pub trait RetOptNone<T> {
        fn value(self) -> Option<T>;
    }
    impl<T> RetOptNone<T> for &RetOpt<T> {
        fn value(self) -> Option<T> {
            None
        }
    }
}

pub type Handler = Rc<dyn Fn(&mut Call<'_, '_>)>;

/// The state of one fake: label, slot names, counts, return values, handlers, IIDs.
pub struct Core {
    label: String,
    slots: &'static [&'static str],
    iid: Option<u32>,
    refs: Cell<i32>,
    counts: Vec<Cell<u32>>,
    quiet: Vec<Cell<bool>>,
    queue: RefCell<Vec<VecDeque<Val>>>,
    ret: RefCell<Vec<Val>>,
    on: RefCell<Vec<Option<Handler>>>,
    iids: RefCell<Vec<(u32, Option<framework::DynObj>)>>,
}

impl Core {
    /// `slots`: the C++ method names in vtable order (overloads `_2`, `_3`, as in the C table).
    pub fn new(label: &str, slots: &'static [&'static str], iid: Option<u32>) -> Core {
        let n = slots.len();
        Core {
            label: label.into(),
            slots,
            iid,
            refs: Cell::new(0),
            counts: (0..n).map(|_| Cell::new(0)).collect(),
            quiet: (0..n).map(|i| Cell::new(i < 3)).collect(),
            queue: RefCell::new(vec![VecDeque::new(); n]),
            ret: RefCell::new(vec![Val::Int(0); n]),
            on: RefCell::new(vec![None; n]),
            iids: RefCell::new(Vec::new()),
        }
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    /// Slot index by method name or number.
    pub fn slot(&self, name: &str) -> usize {
        if let Ok(n) = name.parse::<usize>() {
            assert!(n < self.slots.len(), "fake {}: no slot {n}", self.label);
            return n;
        }
        self.slots.iter().position(|s| *s == name).unwrap_or_else(|| panic!("fake {}: no slot {name}", self.label))
    }
    /// Queues a return value: each call pops one, then the [`Core::ret`] value.
    pub fn push(&self, slot: &str, v: impl Into<Val>) -> &Self {
        let i = self.slot(slot);
        self.queue.borrow_mut()[i].push_back(v.into());
        self
    }
    pub fn ret(&self, slot: &str, v: impl Into<Val>) -> &Self {
        let i = self.slot(slot);
        self.ret.borrow_mut()[i] = v.into();
        self
    }
    pub fn on(&self, slot: &str, f: impl Fn(&mut Call<'_, '_>) + 'static) -> &Self {
        let i = self.slot(slot);
        self.on.borrow_mut()[i] = Some(Rc::new(f));
        self
    }
    pub fn quiet(&self, slot: &str) -> &Self {
        self.quiet[self.slot(slot)].set(true);
        self
    }
    pub fn loud(&self, slot: &str) -> &Self {
        self.quiet[self.slot(slot)].set(false);
        self
    }
    /// The interface lookup also answers `iid`: with `obj`, or, with `None`, the fake itself.
    pub fn iid(&self, iid: u32, obj: Option<framework::DynObj>) -> &Self {
        self.iids.borrow_mut().push((iid, obj));
        self
    }
    pub fn count(&self, slot: &str) -> u32 {
        self.counts[self.slot(slot)].get()
    }
    /// `AddRef` - Release so far (interface hits count as `AddRef`, as in the fake).
    pub fn refs(&self) -> i32 {
        self.refs.get()
    }

    /// One call of slot `slot`: counts, logs, takes the return value and runs the handler.
    pub fn call(&self, slot: usize, args: &mut [Arg<'_>]) -> Val {
        self.counts[slot].set(self.counts[slot].get() + 1);
        if !self.quiet[slot].get() {
            let a: Vec<String> = args.iter().map(Arg::fmt).collect();
            let line = format!("{}.{}({})\n", self.label, self.slots[slot], a.join(","));
            THREAD_STATE.with(|tls| tls.fakes_log.borrow_mut().push_str(&line));
        }
        let q = self.queue.borrow_mut()[slot].pop_front();
        let ret = q.unwrap_or_else(|| self.ret.borrow()[slot].clone());
        let h = self.on.borrow()[slot].clone();
        match h {
            Some(h) => {
                let mut c = Call { slot, args, ret };
                h(&mut c);
                c.ret
            }
            None => ret,
        }
    }

    /// The interface lookup (slot 0): `Some(answer)` when the fake answers `iid`, where answer is the
    /// object given to [`Core::iid`] or `None` for the fake itself.
    pub fn query(&self, iid: u32) -> Option<Option<framework::DynObj>> {
        self.call(0, &mut [Arg::Int(u64::from(iid), 4), Arg::Ptr(1)]);
        let hit = self.iids.borrow().iter().find(|(i, _)| *i == iid).map(|(_, o)| o.clone());
        let hit = hit.or_else(|| (self.iid == Some(iid) || iid == 1).then_some(None));
        if hit.is_some() {
            self.refs.set(self.refs.get() + 1);
        }
        hit
    }
    pub fn add_ref(&self) -> u32 {
        self.call(1, &mut []);
        self.refs.set(self.refs.get() + 1);
        self.refs.get() as u32
    }
    pub fn release(&self) -> u32 {
        self.call(2, &mut []);
        self.refs.set(self.refs.get() - 1);
        self.refs.get() as u32
    }
}

/// One generated fake (`tools/sc4fake.py` output, files in `generated/`): the struct over a [`Core`], its
/// constructor, `Object` (the AddRef/Release/QI log) and, per trait, one line per vtable slot:
///
/// ```ignore
/// crate::fakes::recording_fake! {
///     mod fake_cigzcursor; struct FakeCursorInterface: dyn av_iface::gz::IGZCursor;
///     uses { use av_iface::*; use av_iface::gz::*; }
///     slots ["the interface lookup", "AddRef", "Release", ...]; iid Some(0x834c471e);
///     impl av_iface::gz::IGZCursor {
///         5 fn init() -> bool [] |v| v.int() as u8 != 0;          // slot, Rust name, args, return
///         7 fn set_cursor(p0: bool) [crate::fakes::Arg::Bool(p0)];
///         raw { fn generic<T>(&self) { unimplemented!("fake: generic") } }
///     }
/// }
/// ```
///
/// The receiver is always `&self` (written by the macro: `self` is hygienic); the `|v|` closure
/// reads the fake's return value. A method the slot form cannot express goes in `raw { }`.
macro_rules! recording_fake {
    (
        mod $m:ident; struct $st:ident: $face:ty;
        uses { $($u:item)* }
        slots [$($slot_name:literal),* $(,)?]; iid $iid:expr;
        $(impl $tr:path {
            $($slot:literal fn $name:ident($($p:ident: $t:ty),* $(,)?) $(-> $r:ty)? [$($a:expr),* $(,)?] $(|$v:ident| $ret:expr)?;)*
            $(raw { $($raw:tt)* })?
        })*
    ) => {
        #[allow(non_snake_case, non_camel_case_types, unused_imports, unused_variables, unused_mut, dead_code,
                unreachable_code, clippy::all)]
        pub mod $m {
            use av_iface::prelude::RoleLookup as _;
            $($u)*
            use $crate::fakes::ret::*;
            /// Slot names of the concrete class's vtable group.
            pub const SLOTS: &[&str] = &[$($slot_name),*];
            pub const IID: Option<u32> = $iid;
            pub struct $st {
                pub core: $crate::fakes::Core,
                me: ::std::rc::Weak<$st>,
            }
            impl $st {
                /// A fake whose log lines start with `label.`; its address prints as `label`.
                pub fn new(label: &str) -> ::std::rc::Rc<$st> {
                    let rc = ::std::rc::Rc::new_cyclic(|me| $st { core: $crate::fakes::Core::new(label, SLOTS, IID), me: me.clone() });
                    $crate::fakes::name_ptr(::std::rc::Rc::as_ptr(&rc) as *const () as usize, label);
                    rc
                }
            }
            impl ::std::ops::Drop for $st {
                /// The name `new` gave this address goes with the fake ([`forget_ptr`]).
                fn drop(&mut self) { $crate::fakes::forget_ptr(self as *const $st as usize); }
            }
            impl ::std::ops::Deref for $st {
                type Target = $crate::fakes::Core;
                fn deref(&self) -> &$crate::fakes::Core { &self.core }
            }
            impl ::framework::Object for $st {
                // the fake plays its own interface
                fn sync_role(self: ::std::rc::Rc<Self>, handle: *const (), want: ::std::any::TypeId) -> bool {
                    if want != ::std::any::TypeId::of::<$face>() {
                        return false;
                    }
                    let me: ::std::rc::Rc<$face> = self;
                    ::framework::concrete_slot::set_role_at::<$face>(handle, Some(&me));
                    true
                }
                fn by_id(self: ::std::rc::Rc<Self>, iid: u32) -> Option<::framework::DynObj> {
                    Some(self.core.query(iid)?.unwrap_or(self))
                }
                // the fake's recorded count (AddRef/Release on it are logged)
                fn count_op(&self, op: ::framework::refcount::Op) -> u32 {
                    match op {
                        ::framework::refcount::Op::AddRef => self.core.add_ref(),
                        ::framework::refcount::Op::Release => self.core.release(),
                        ::framework::refcount::Op::Get => self.core.refs() as u32,
                    }
                }
            }
            $(impl $tr for $st {
                $(fn $name(&self, $($p: $t),*) $(-> $r)? {
                    let __v = self.core.call($slot, &mut [$($a),*]);
                    $(let $v = __v; $ret)?
                })*
                $($($raw)*)?
            })*
        }
        pub use $m::$st;
    };
}
pub(crate) use recording_fake;

mod generated;
use crate::thread_state::THREAD_STATE;
pub use generated::*;
