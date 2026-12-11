use super::*;

/// A stopped visual effect whose holder has released it goes back to the free list on the next `DeactivateUnusedVisualEffects` pass, so the pool can reuse it. One still held stays active.
/// A stopped effect whose only remaining reference is the pool's loses its components, and its index returns to the free list. `CreateVisualEffect` adds a reference for the caller's copy, which the caller releases when done.
/// Holders release by dropping the `Rc`. With a hand-kept count nothing was ever freed (free list empty, 74 active at t0 and growing in every disaster).
#[test]
fn a_released_stopped_effect_is_freed() {
    let m = EffectsManager::new();
    let mut held = None;
    let mut released = None;
    m.finish_create_visual_effect(-1, |_| {}, &mut held);
    m.finish_create_visual_effect(-1, |_| {}, &mut released);
    m.activate_new_visual_effects();
    assert_eq!(*m.active_visual.borrow(), vec![0, 1]);
    drop(released);
    m.deactivate_unused_visual_effects();
    assert_eq!(*m.active_visual.borrow(), vec![0], "the held one stays active");
    assert_eq!(*m.free_visual_slots.borrow(), vec![1], "the released one is free (+0xd30)");
    drop(held);
}
