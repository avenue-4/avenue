//! Behaviour tests of EffectsParser, the reader of the effects scripts (`.fx`): the commands
//! it feeds into the effects manager's collection. Through the test facade only
//! (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;
use framework::cast::*;

const CLSID_EFFECTS_PARSER: u32 = 0xa956_ad14;
const CLSID_EFFECTS_MANAGER: u32 = 0x4982_2f75;

fn parser_and_manager(w: &World) -> (Rc<dyn EffectsParserInterface>, Rc<dyn EffectsManagerInterface>) {
    let p = w.create::<dyn EffectsParserInterface>(CLSID_EFFECTS_PARSER).expect("cISC4EffectsParser");
    let m = w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager");
    p.init();
    (p, m)
}

fn parse(p: &dyn EffectsParserInterface, lines: &[&str]) {
    p.parse_begin();
    for l in lines {
        p.parse_command(l);
    }
    p.parse_end_success();
    p.parse_end();
}

fn create(m: &Rc<dyn EffectsManagerInterface>, name: &str) -> Option<Rc<dyn VisualEffectInterface>> {
    let mut out = None;
    m.create_visual_effect_by_name(name, &mut out).then(|| out.expect("a true CreateVisualEffect stores the effect"))
}

/// Behaviour: the parser is ready only once it has a manager; `SetManager` takes the manager's collection, so an `effect ... end` block lands in the manager: the effect then exists, with the flags of its switches (`-hardStop` is flag 2, the one `Stop(0)` reads).
/// Why: the effects of the plugin folder's main.fx and of `-effects:off` (Effects/config.fx) reach the game only through this path.
#[test]
fn an_effect_block_lands_in_the_managers_collection() {
    let ready = original!("cSC4EffectsParser::ReadyToParse", "manager != null");
    let set = original!("cSC4EffectsParser::SetManager", "the manager's cISC4EffectsCollection is kept");
    let end = original!("cGroupEffectCommand::EndBlock", "AddEffectDescription through the collection");
    let hard = original!("cGroupEffectCommand::Parse", "-hardStop sets flag bit 2 (|= 4)");
    let w = World::builder().classes(av_effects::CLASSES).no_resources().build();
    let (p, m) = parser_and_manager(&w);
    assert!(!p.ready_to_parse(), "{ready}");
    p.set_manager(Some(&m));
    assert!(p.ready_to_parse(), "{ready}");
    parse(&*p, &["effect Script_Fx -hardStop -priority 2", "end"]);
    assert!(m.has_visual_effect("script_fx"), "{set} {end}");
    let e = create(&m, "script_fx").expect("script_fx");
    assert!(e.check_effect_flag(2), "{hard}");
    e.start(VisualEffectTransitionType::SOFT);
    e.stop(VisualEffectTransitionType::SOFT);
    assert!(!e.is_started(), "{hard}");
}

/// Behaviour: an effect's priority must be 1..5; out of range the command fails with an argument-out-of-range error, the block never starts and the effect is not added. The name was already taken, so the rest of that parse refuses every later `effect` as nested; the next parse starts clean.
/// Why: the priority is compared with the render properties' effect detail (1..5) by `CreateVisualEffect`; a typo in one effect of a modder's main.fx hides the effects after it.
#[test]
fn an_effect_priority_out_of_range_is_refused() {
    let range =
        original!("cGroupEffectCommand::Parse", "priority outside 1..5 is a cParseError, after the name is kept");
    let clean = original!("cSC4EffectsParser::ParseEnd", "the block names are emptied");
    let w = World::builder().classes(av_effects::CLASSES).no_resources().build();
    let (p, m) = parser_and_manager(&w);
    p.set_manager(Some(&m));
    parse(&*p, &["effect bad_fx -priority 6", "end", "effect next_fx -priority 5", "end"]);
    assert!(!m.has_visual_effect("bad_fx"), "{range}");
    assert!(!m.has_visual_effect("next_fx"), "{range}");
    parse(&*p, &["effect good_fx -priority 5", "end"]);
    assert!(m.has_visual_effect("good_fx"), "{clean}");
}

/// Behaviour: `setPriority name n [other]` remaps a later `effect name` block of the same parse: the effect takes priority n (no 1..5 check) and is filed under `other` when given.
/// A remap is stored under its name without overwriting an existing one. When a remap is found, the effect's priority is set to it and, if `other` is not empty, its name becomes `other`; the remap is marked used and a `-priority` switch is skipped. Remaps are cleared at the start of each parse.
/// Why: the shipped scripts lower or rename effects per detail level without editing them.
#[test]
fn set_priority_remaps_a_later_effect() {
    let remap = original!("cEffectRemapCommand::Parse", "the remap of the name is kept for the parse");
    let applied = original!("cGroupEffectCommand::Parse", "a remap gives the priority and the new name");
    let w = World::builder().classes(av_effects::CLASSES).no_resources().build();
    let (p, m) = parser_and_manager(&w);
    p.set_manager(Some(&m));
    parse(
        &*p,
        &["setPriority fx 3 fx_new", "effect fx_new -hardStop -priority 2", "end", "effect fx -priority 1", "end"],
    );
    assert!(!m.has_visual_effect("fx"), "{applied}");
    assert!(m.has_visual_effect("fx_new"), "{remap} {applied}");
    // the remapped one (priority 3, no flags) beats the -priority 2 -hardStop one
    let e = create(&m, "fx_new").expect("fx_new");
    assert!(!e.check_effect_flag(2), "{applied}");
}

/// Behaviour: each switch of an `effect` block sets its own bit of the effect's flags: viewRelative 0, noAutoStop 1, hardStop 2, rigid 3, noPropagate 4, applyCursor 5, ignoreOrientation 6, noLODStop 7, manualRestart 8; nothing else is set.
/// The flags are read back as a 9-bit set.
/// Why: the game's scripts (Effects/config.fx, plugins' main.fx) choose how an effect stops, follows the view or takes the cursor only through these bits.
#[test]
fn each_effect_switch_sets_its_flag_bit() {
    let parse_bits = original!("cGroupEffectCommand::Parse", "the switch table and manualRestart |= 0x100");
    let check = original!("cSC4VisualEffect::CheckEffectFlag", "bitset<9>::test");
    let w = World::builder().classes(av_effects::CLASSES).no_resources().build();
    let (p, m) = parser_and_manager(&w);
    p.set_manager(Some(&m));
    let switches = [
        "viewRelative",
        "noAutoStop",
        "hardStop",
        "rigid",
        "noPropagate",
        "applyCursor",
        "ignoreOrientation",
        "noLODStop",
        "manualRestart",
    ];
    for (bit, sw) in switches.iter().enumerate() {
        parse(&*p, &[&format!("effect fx_{sw} -{sw}"), "end"]);
        let e = create(&m, &format!("fx_{sw}")).unwrap_or_else(|| panic!("fx_{sw}"));
        for b in 0..9 {
            assert_eq!(e.check_effect_flag(b), b == bit.trunc::<u32>(), "{parse_bits} {check}: -{sw}, bit {b}");
        }
    }
}
