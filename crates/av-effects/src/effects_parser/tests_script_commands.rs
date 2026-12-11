//! The effects parser is fed whole script lines, the way the game feeds it `.fx` files. A real effects manager supplies the collection (the parser queries it for the effects collection interface), and the tests read back what each command stored: particle blocks (rate, life, force attractor, model), message triggers and effect blocks naming particles.
use super::*;
use crate::effects_manager::EffectsManager;
use framework::object::RoleLookup;

fn setup() -> (Rc<EffectsParser>, Rc<EffectsManager>) {
    let p = EffectsParser::new();
    CommandParserInterface::init(&*p);
    let m = EffectsManager::new();
    p.set_manager_effects(Some(&(m.clone() as Rc<dyn EffectsManagerInterface>)));
    (p, m)
}

fn run(p: &EffectsParser, lines: &[&str]) -> Result<(), ParseError> {
    for l in lines {
        CommandParserInterface::parse_command(p, l)?;
    }
    Ok(())
}

fn particles(m: &EffectsManager, name: &str) -> Option<FxParticlesDescription> {
    let mut d = FxParticlesDescription::new();
    m.collection.get_particle_description(name, Some(&mut d)).then_some(d)
}

/// The parser starts with its light field at 2.0, priority 1 and no flags set. It answers interface queries for the effects-parser and command-parser interfaces.
#[test]
fn ctor_defaults_and_qi() {
    let p = EffectsParser::new();
    assert_eq!(p.light.borrow().float_30.to_bits(), 0x4000_0000);
    assert_eq!(p.priority(), 1);
    assert_eq!(p.effect_flags(), 0);
    assert!(Rc::clone(&p).by_id(0x6956_babc).is_some());
    assert!(p.role::<dyn EffectsParserInterface>().is_some());
    assert!(p.role::<dyn CommandParserInterface>().is_some());
    assert!(Rc::clone(&p).by_id(0x1234).is_none());
}

/// A `particles` block is added to the collection at `end`, holding what its commands wrote: `rate a b` replaces the rate vector; `life a d` sets the minimum and maximum life to `a-d` and `a+d`, and `-preroll x` sets the preroll; `force -attractor a p...` stores `a` in one slot and the remaining values in another.
#[test]
fn particles_block_rate_life_and_attractor() {
    let (p, m) = setup();
    run(&p, &["particles smoke", "rate 10 20", "life 2 0.5 -preroll 1", "force -attractor 3 1 2", "end"]).unwrap();
    let d = particles(&m, "smoke").expect("the block's description is added at end");
    assert_eq!(d.base.floats_98, vec![10.0, 20.0]);
    assert_eq!((d.base.float_18, d.base.float_1c, d.base.float_28), (1.5, 2.5, 1.0));
    assert_eq!(d.base.float_238, 3.0);
    assert_eq!(d.base.floats_220, vec![1.0, 2.0]);
    assert!(particles(&m, "fog").is_none());
}

#[test]
fn particles_inject_rate() {
    let (p, m) = setup();
    run(&p, &["particles burst", "rate -inject 7", "end"]).unwrap();
    let d = particles(&m, "burst").unwrap();
    assert_eq!(d.base.floats_98, vec![7.0]);
    assert_ne!(d.base.qword_0 & 2, 0);
}

/// `modelID name id` maps the lower-cased name to the id. `model name` inside a particles block sets the model flag, sets a mode field to 3 and stores the id in another field. An unknown name produces "No such model: '<name>'" using the script's spelling.
#[test]
fn particles_model_ids() {
    let (p, m) = setup();
    run(&p, &["modelID Rock 0x123", "particles debris", "model ROCK", "end"]).unwrap();
    let d = particles(&m, "debris").unwrap();
    assert_eq!(d.base.dword_128, 0x123);
    assert_eq!(d.base.byte_12c, 3);
    assert_ne!(d.base.qword_10 & 1, 0);
    let (p, _) = setup();
    let err = run(&p, &["particles debris", "model Nope"]).unwrap_err();
    assert_eq!(err.message, "No such model: 'Nope'");
}

/// `messageTrigger id name` passes `(ParseUint(id), name)` to the collection's message-trigger registration.
#[test]
fn message_trigger_reaches_the_collection() {
    let (p, m) = setup();
    run(&p, &["messageTrigger 0x1234 Boom"]).unwrap();
    let st = m.collection.s.borrow();
    assert_eq!(st.triggers.len(), 1);
    assert_eq!((st.triggers[0].trigger_id, st.triggers[0].name.as_str()), (0x1234, "Boom"));
}

/// An `effect` block's `particleEffect name` requires a known particle description and pushes one record; `end` adds the effect.
#[test]
fn effect_block_names_known_particles() {
    let (p, m) = setup();
    run(&p, &["particles smoke", "rate 1", "end", "effect fx", "particleEffect smoke", "end"]).unwrap();
    let mut e = FxEffectDescription::default();
    assert!(m.collection.get_effect_description("fx", Some(&mut e)));
    assert_eq!(e.descriptions.len(), 1);
    assert_eq!(e.descriptions[0].name, "smoke");
    let (p, m) = setup();
    assert!(run(&p, &["effect fx", "particleEffect nothing"]).is_err());
    assert!(!m.collection.get_effect_description("fx", None));
}
