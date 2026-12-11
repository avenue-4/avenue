//! Covers `CreateComponentFromDescription` with a type-0 model-based description (flag bit 0 set, float field 0.0). Two copies are chained, with the second copy's flag bit 1 set, and the second has float parameter `0x101` set to the stored value times 1. Also covers the component-effect slots of the model-based particles effect through [`ModelBasedComponent`].
use super::*;

/// An empty terrain map: zero cell size and zero cell counts.
struct StubTerrainMap;
impl Object for StubTerrainMap {}
impl FakeTerrainMapInterface for StubTerrainMap {
    fn cell_width(&self) -> f32 {
        0.0
    }
    fn cell_count_x(&self) -> i32 {
        0
    }
    fn cell_count_z(&self) -> i32 {
        0
    }
}

/// An effects manager that knows no effect names.
struct StubEffectsManager;
impl Object for StubEffectsManager {}
impl FakeEffectsManagerInterface for StubEffectsManager {
    fn has_visual_effect(&self, _name: &str) -> bool {
        false
    }
}

fn manager_with_model_based_description() -> Rc<EffectsManager> {
    // The particles effect's init path reads the terrain map through the service locator, so the test installs a fake terrain map first.
    ctx().set_terrain_map(Some(Rc::new(StubTerrainMap) as Rc<dyn TerrainMapInterface>));
    ctx().set_effects_manager(Some(Rc::new(StubEffectsManager) as Rc<dyn EffectsManagerInterface>));
    let mgr = EffectsManager::new();
    let mut d = FxParticlesDescription::new();
    d.base.qword_10 = 1;
    d.base.float_278 = 0.0;
    mgr.collection.s.borrow_mut().particles.push(Rc::new(d));
    mgr
}

fn rec(copies: u16, chain: bool) -> DescriptionRec {
    DescriptionRec {
        byte_18: 0,
        dword_20: if chain { 2 } else { 0 },
        word_62: copies,
        word_64: 3,
        int_7c: 0,
        ..Default::default()
    }
}

#[test]
fn model_based_copies_are_chained_components() {
    let mgr = manager_with_model_based_description();
    let mut comp = ComponentRec::default();
    let mut chain = None;
    mgr.create_component_from_description(&rec(2, true), &mut comp, &mut chain);
    assert_eq!(mgr.model_based_effects.borrow().len(), 2);
    let pool: Vec<Rc<ModelBasedParticlesEffectObj>> =
        mgr.model_based_effects.borrow().iter().flatten().cloned().collect();
    let first = &pool[0];
    let second = pool[1].clone();
    // SetChainSystem(second) on the first; *chain is the second.
    assert!(first.chain().as_ref().is_some_and(|c| Rc::ptr_eq(c, &second)));
    let last = chain.clone().unwrap();
    assert!(Rc::ptr_eq(&last, &second));
    // The record keeps the last copy as its component (AddRef through the handle).
    let c = comp.component.clone().expect("component");
    let n = c.add_ref();
    assert_eq!(c.release(), n - 1);
    assert_eq!(second.base.effect.sim.ref_count.get(), n - 1);
    ctx().set_effects_manager(None);
    ctx().set_terrain_map(None);
}

/// A model-based record without the chain flag clears the chain: the original keeps a model-based
/// effect as the chain only when the record's flag bit 1 is set (at runtime it never holds an
/// unflagged one).
#[test]
fn without_chain_flag_the_chain_is_cleared() {
    let mgr = manager_with_model_based_description();
    let mut comp = ComponentRec::default();
    let mut chain = Some(ModelBasedParticlesEffect::new_rc());
    mgr.create_component_from_description(&rec(1, false), &mut comp, &mut chain);
    assert!(chain.is_none());
    assert!(comp.component.is_some());
    ctx().set_effects_manager(None);
    ctx().set_terrain_map(None);
}

/// Parameter 13 of `SetVoidParams` stores the pointer in a field and sets a flag. Also covers `Stop` and `IsStarted` on an effect that was never started.
#[test]
fn component_slots_reach_the_model_based_effect() {
    let m = ModelBasedParticlesEffect::new_rc();
    let c = ModelBasedComponent(m.clone());
    let mut x = 7u32;
    let p = (&raw mut x).cast::<std::ffi::c_void>();
    assert!(c.set_void_params(VisualEffectParamType(13), &[p]));
    assert_eq!(m.void_param13.get(), Some(p));
    assert!(!c.is_started());
    c.stop(VisualEffectTransitionType(0));
    assert!(!c.is_started());
    // AddRef/Release on the effect's own count (a Release at 1 is FinalRelease instead).
    assert_eq!(c.add_ref(), 1);
    assert_eq!(c.add_ref(), 2);
    assert_eq!(c.release(), 1);
    assert_eq!(m.base.effect.sim.ref_count.get(), 1);
}
