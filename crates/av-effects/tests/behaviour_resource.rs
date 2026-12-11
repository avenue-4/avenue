//! Behaviour tests of the shipped effects: EffectsResource records (type 0xea5118b0) read
//! by EffectsResourceFactory from the game's .dat files, and the script command that loads
//! one into the effects manager. Through the test facade only (docs/CONTRACT-TESTS.md); the
//! inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::dat::BytesRecord;
use av_testkit::original;

const CLSID_EFFECTS_PARSER: u32 = 0xa956_ad14;
const CLSID_EFFECTS_MANAGER: u32 = 0x4982_2f75;
const CLSID_EFFECTS_RESOURCE_FACTORY: u32 = 0xea51_18b5;
/// The effects resource type and group; the lookup key is `{0xea5118b0, 0xea5118b1, id}`.
const EFFECTS_TYPE: u32 = 0xea51_18b0;
const EFFECTS_GROUP: u32 = 0xea51_18b1;

fn class(clsid: u32) -> Rc<dyn Object> {
    let c = av_effects::CLASSES.iter().find(|c| c.clsid == clsid).expect("a class of av_effects::CLASSES");
    (c.create)()
}

/// The game's World: the shipped archives, with EffectsResourceFactory as the factory of the
/// effects type (the `RegisterObjectFactory` the director's class table leads to).
fn game_world() -> World {
    let factory =
        class(CLSID_EFFECTS_RESOURCE_FACTORY).role::<dyn PersistResourceFactory>().expect("cIGZPersistResourceFactory");
    World::builder()
        .classes(av_effects::CLASSES)
        .resources(Dat::Game)
        .resource_factory(EFFECTS_TYPE, move |key, bytes| {
            let record: Rc<dyn PersistDBRecord> = BytesRecord::new(*key, bytes.to_vec());
            let mut out = None;
            factory.create_instance_from_record(&record, 1, &mut out, 0, None).then_some(())?;
            out?.role::<dyn Object>()
        })
        .build()
}

/// The game ships one effects resource in the effects group. `loadResource 1` in an effects script fetches it through the resource manager and merges it into the manager's collection, which then holds the shipped effects (over a thousand, such as the toxic spill, the demolition dust and the airport lights).
/// The editions' data differ: the Mac edition's record adds `foam_splash_terrain`, which the Windows Steam record does not have, so that effect is checked only when the record names it.
/// The fetched resource's effects are added to the target collection, and the record is read from a stream that accepts version 3 or 4.
/// Why: the bulk effects load reads the same key first. Without it the city has no smoke, fire or construction dust.
#[test]
fn the_shipped_effects_resource_loads_into_the_manager() {
    let load = original!("cLoadResourceCommand::Parse", "GetResource of {0xea5118b0, 0xea5118b1, id}, AddToCollection");
    let merge = original!("cSC4EffectsResource::AddToCollection", "the resource's collection goes into the target's");
    let read = original!("cSC4EffectsResourceFactory::SerialRead", "the record's stream into Read");
    if !Dat::Game.installed() {
        return;
    }
    let w = game_world();
    let keys = w.resource_keys(EFFECTS_TYPE);
    assert!(keys.contains(&(EFFECTS_GROUP, 1)), "{load}: the shipped key, got {keys:x?}");
    let p = w.create::<dyn EffectsParserInterface>(CLSID_EFFECTS_PARSER).expect("cISC4EffectsParser");
    let m = w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager");
    p.init();
    p.set_manager(Some(&m));
    assert!(!m.has_visual_effect("toxic_spill"), "{load}: empty before");
    p.parse_begin();
    p.parse_command("loadResource 1");
    p.parse_end_success();
    p.parse_end();
    let record = w.resource(EFFECTS_TYPE, EFFECTS_GROUP, 1).expect("the shipped record");
    let mac_only = "foam_splash_terrain";
    let named = record.windows(mac_only.len()).any(|bytes| bytes == mac_only.as_bytes());
    for name in ["toxic_spill", "demolish_group_small", "707_lights"].into_iter().chain(named.then_some(mac_only)) {
        assert!(m.has_visual_effect(name), "{load} {merge} {read}: {name}");
    }
}
