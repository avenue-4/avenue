use super::*;

/// A subclass that embeds the base and overrides nothing.
#[derive(Default)]
struct Sub {
    base: AutomataStateBase,
    extra: u32,
}
impl AutomataState for Sub {
    fn base(&self) -> &AutomataStateBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut AutomataStateBase {
        &mut self.base
    }
}

/// A state reaches its subclass only through the class its owner asked for, and no other; the base class's slots stay at the trait's defaults.
/// Shutdown releases the state's handle, and stops its sound effect only when the handle is non-zero. A subclass without its own shutdown uses this default.
/// Why: callers cast `FindState(n)` to the subclass that state number names, e.g. state 16 is cast to the player-drive state type.
#[test]
fn as_state_reaches_the_subclass_only() {
    let mut s: Box<tAutomataState> = Box::new(Sub { extra: 7, ..Default::default() });
    assert_eq!(s.as_state::<Sub>().map(|x| x.extra), Some(7));
    assert!(s.as_state::<AutomataStateBase>().is_none(), "the base is a field, not the class");
    s.as_state_mut::<Sub>().unwrap().extra = 9;
    assert_eq!(s.as_state::<Sub>().unwrap().extra, 9);
    let b: Box<tAutomataState> = Box::<AutomataStateBase>::default();
    assert!(b.as_state::<Sub>().is_none());
    assert!(b.as_state::<AutomataStateBase>().is_some());
}
