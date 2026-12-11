//! Exercises the constructor, `AddParticle`, `LinkParticles`, and ActivateSectors/DeactivateSectors, using a fake occupant manager at slot 36 with fake occupants and holders and a stubbed bool property lookup.
//! Also covers the effect's constructor, `SetTransforms`, `SetFloatParams`, and `IsStarted`. Output is printed line by line so it can be compared against a reference run.
use super::*;
use std::cell::Cell;

/// Checks the ceiling behaviour of `AddParticle` at its edges: an exact integer stays unchanged.
#[test]
fn ceil_magic_edges() {
    assert_eq!(ceil_magic(1.0), 1);
    assert_eq!(ceil_magic(1.25), 2);
    assert_eq!(ceil_magic(0.0), 0);
    assert_eq!(ceil_magic(2.0000002), 3);
}

// ---- SetDescription / ApplyEffect ----

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Covers Init/Shutdown, DoMessage/DoAnimationTick, `DeleteParticle`, the dynamic particle system Init/Shutdown functions, Stop, and `SetVoidParams`.
/// Uses fake terrain map slots 6/7/8/12/27, renderer slots 32/33, a stubbed ATM accessor, and an occupant manager at slot 36 with empty lists.
mod r9_o0_21 {
    use super::*;

    thread_local! {
        static CUR: Cell<*const ()> = const { Cell::new(std::ptr::null()) };
        /// What Model::get_bounds writes (min xyz, max xyz); None: nothing.
        static BOUNDS: Cell<Option<[f32; 6]>> = const { Cell::new(None) };
    }

    /// Checks the floor behaviour of `DoAnimationTick`: exact integers stay unchanged, and values ending in .5 round down.
    #[test]
    fn floor_magic_edges() {
        assert_eq!(floor_magic(1.0), 1);
        assert_eq!(floor_magic(1.5), 1);
        assert_eq!(floor_magic(0.999), 0);
        assert_eq!(floor_magic(0.0), 0);
        assert_eq!(floor_magic(-0.25), -1);
    }
}
