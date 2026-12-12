//! #[fakeable]: the generated fake trait defaults to unreachable!, overrides win, default methods
//! of the interface stay, generic traits and generic methods forward.

use std::cell::Cell;

pub trait Base {
    fn base_id(&self) -> u32;
}

#[av_derive::fakeable]
pub trait ThingInterface: Base {
    fn get(&self) -> u32;
    fn set(&self, v: u32, p: (u8, u8));
    fn add(&self, a: u32, b: &mut u32) -> bool;
    /// a default method stays the trait's
    fn twice(&self) -> u32 {
        self.get() * 2
    }
    fn generic<T: Default + Into<u64>>(&self) -> u64
    where
        Self: Sized;
    /// # Safety
    /// Test trait: `p` must be readable (the fake never reads it).
    unsafe fn raw(&self, p: *const u8) -> u8;
}

#[av_derive::fakeable]
pub trait Grid<T: Copy> {
    fn at(&self, x: i32) -> T;
}

struct Fake {
    v: Cell<u32>,
}
impl Base for Fake {
    fn base_id(&self) -> u32 {
        9
    }
}
impl FakeThingInterface for Fake {
    fn get(&self) -> u32 {
        self.v.get()
    }
    fn set(&self, v: u32, _p: (u8, u8)) {
        self.v.set(v);
    }
    fn generic<T: Default + Into<u64>>(&self) -> u64
    where
        Self: Sized,
    {
        T::default().into() + 1
    }
}

struct G;
impl FakeGrid<u8> for G {
    // The fake answers the low byte of the index.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn at(&self, x: i32) -> u8 {
        x as u8
    }
}

#[test]
fn overrides_answer_through_the_interface() {
    let f = Fake { v: Cell::new(0) };
    let t: &dyn ThingInterface = &f;
    t.set(21, (0, 0));
    assert_eq!(t.get(), 21);
    assert_eq!(t.twice(), 42, "the interface's default body runs over the override");
    assert_eq!(t.base_id(), 9);
    assert_eq!(ThingInterface::generic::<u32>(&f), 1);
    let g: &dyn Grid<u8> = &G;
    assert_eq!(g.at(7), 7);
}

#[test]
#[should_panic(expected = "fake ThingInterface::add")]
fn missing_method_is_unreachable() {
    let f = Fake { v: Cell::new(0) };
    let mut b = 0;
    (&f as &dyn ThingInterface).add(1, &mut b);
}

#[test]
#[should_panic(expected = "fake ThingInterface::raw")]
fn missing_unsafe_method_is_unreachable() {
    let f = Fake { v: Cell::new(0) };
    // SAFETY: the fake panics before reading the pointer, so the null is never dereferenced.
    unsafe { (&f as &dyn ThingInterface).raw(std::ptr::null()) };
}

#[test]
#[should_panic(expected = "fake Grid::at")]
fn generic_trait_default_is_unreachable() {
    struct H;
    impl FakeGrid<i16> for H {}
    (&H as &dyn Grid<i16>).at(0);
}

// ---- default bodies can be overridden ------------------------------------------------------

/// A fake that overrides a method the interface gives a default body: the override answers, and
/// the interface's other default bodies call it.
struct Twice;
impl Base for Twice {
    fn base_id(&self) -> u32 {
        0
    }
}
impl FakeThingInterface for Twice {
    fn get(&self) -> u32 {
        5
    }
    fn twice(&self) -> u32 {
        99
    }
}

#[test]
fn default_body_override_answers() {
    let t: &dyn ThingInterface = &Twice;
    assert_eq!(t.twice(), 99, "the fake's override, not the interface's default");
    let f = Fake { v: Cell::new(4) };
    assert_eq!((&f as &dyn ThingInterface).twice(), 8, "no override: the interface's default body");
}

// ---- no_blanket: generic traits that a sibling implements generically -----------------------

#[av_derive::fakeable(no_blanket)]
pub trait Gen<T>: Base {
    fn cell(&self, x: i32) -> T;
    fn put(&self, x: i32, v: T);
    fn size(&self) -> i32 {
        16
    }
}

/// The real class: `impl<T> IGen<T> for Real<T>`, which a blanket impl over `FakeGen<T>` would
/// overlap (av_lib's `impl<T> SimGridInterface<T> for SimGrid<T>`).
struct Real<T>(Vec<T>);
impl<T> Base for Real<T> {
    fn base_id(&self) -> u32 {
        1
    }
}
impl<T: Copy> Gen<T> for Real<T> {
    // A negative index is out of range, as with any slice index.
    #[allow(clippy::cast_sign_loss)]
    fn cell(&self, x: i32) -> T {
        self.0[x as usize]
    }
    fn put(&self, _x: i32, _v: T) {}
}

struct GenFake<T>(std::marker::PhantomData<T>, Cell<i32>);
impl<T> Base for GenFake<T> {
    fn base_id(&self) -> u32 {
        2
    }
}
impl<T: Default> FakeGen<T> for GenFake<T> {
    fn cell(&self, x: i32) -> T {
        self.1.set(x);
        T::default()
    }
    fn size(&self) -> i32 {
        3
    }
}
fake_impl_Gen!([T: Default] GenFake<T>);

#[test]
fn no_blanket_generic_trait_forwards() {
    let r = Real(vec![7u8, 8]);
    assert_eq!((&r as &dyn Gen<u8>).cell(1), 8);
    let g = GenFake::<u16>(std::marker::PhantomData, Cell::new(0));
    let d: &dyn Gen<u16> = &g;
    assert_eq!(d.cell(5), 0);
    assert_eq!(g.1.get(), 5);
    assert_eq!(d.size(), 3, "a default-bodied override forwards too");
    assert_eq!(d.base_id(), 2);
}

#[test]
#[should_panic(expected = "fake Gen::put")]
fn no_blanket_missing_method_is_unreachable() {
    let g = GenFake::<u16>(std::marker::PhantomData, Cell::new(0));
    (&g as &dyn Gen<u16>).put(0, 1);
}

// ---- supertraits that are fakeable themselves -------------------------------------------------

#[av_derive::fakeable]
pub trait Super {
    fn sup(&self) -> u32;
    fn sup_default(&self) -> u32 {
        self.sup() + 1
    }
}
#[av_derive::fakeable]
pub trait Sub: Super {
    fn sub(&self) -> u32;
}

/// One fake of the sub-interface: the supertrait comes from its own fake, so only the methods
/// the test uses are written, at both levels.
struct Chain;
impl FakeSuper for Chain {
    fn sup(&self) -> u32 {
        10
    }
}
impl FakeSub for Chain {
    fn sub(&self) -> u32 {
        // a concrete fake sees both `FakeSuper::sup` and `ISuper::sup`: name the interface
        Super::sup(self) * 2
    }
}

#[test]
fn supertrait_fake_chains() {
    let s: &dyn Sub = &Chain;
    assert_eq!(s.sub(), 20);
    let up: &dyn Super = s;
    assert_eq!(up.sup_default(), 11, "the supertrait's default body over its fake");
}

// include_from_manifest_dir!: the file named by CARGO_MANIFEST_DIR + the literals is included, directly and
// through a macro_rules `$name:literal` (how test_fakes::fakes! calls it).
mod direct {
    av_derive::include_from_manifest_dir!("/tests/fixtures/", "included", ".rs");
}
macro_rules! include_named {
    ($name:literal) => {
        mod via_macro {
            av_derive::include_from_manifest_dir!("/tests/fixtures/", $name, ".rs");
        }
    };
}
include_named!("included");

#[test]
fn include_from_manifest_dir_includes_the_file() {
    assert_eq!(direct::included_answer(), 42);
    assert_eq!(via_macro::included_answer(), 42);
}
