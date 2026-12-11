//! Night textures of custom (BAT) building models. The lit-state effect looks the night texture (day instance + 0x8000) up only through the single-id binding lookup, whose key always uses the base-game group 0x1abe787d. Custom BAT models keep their FSH textures in the model's own group, which the day texture falls back to, so their night lights never showed. With the `night_texture_lookup` rule set to `ModelGroupThenId`, the night texture is looked up in the day texture's group first. The base-game path is unchanged (see [`super::night_texture_binding`]).
use super::*;

const BAT_GROUP: u32 = 0x5c3b_1a27;
const DAY: u32 = 0x0003_1200;
const NIGHT: u32 = DAY + 0x8000;

/// A factory whose by-key lookup finds only `key_hit` and whose by-id lookup (group 0x1abe787d)
/// finds only `id_hit`, each with its own texture. It records which lookups ran (`"key"` / `"id"`).
struct Factory {
    key_hit: Option<PersistResourceKey>,
    id_hit: Option<u32>,
    tex: [TextureBindingRef; 2],
    calls: RefCell<Vec<String>>,
}
impl Object for Factory {}
impl FakeTextureBindingFactoryInterface for Factory {
    fn get_binding_by_key(&self, key: &PersistResourceKey) -> Option<Rc<TextureBindingRef>> {
        self.calls.borrow_mut().push("key".to_string());
        (self.key_hit == Some(*key)).then(|| Rc::new(self.tex[0].clone()))
    }
    fn get_binding_by_id(&self, id: u32) -> Option<Rc<TextureBindingRef>> {
        self.calls.borrow_mut().push("id".to_string());
        (self.id_hit == Some(id)).then(|| Rc::new(self.tex[1].clone()))
    }
}

fn factory(key_hit: Option<PersistResourceKey>, id_hit: Option<u32>) -> (Factory, [TextureBindingRef; 2]) {
    let tex = [TextureBindingRef::standalone(vec![]), TextureBindingRef::standalone(vec![])];
    (Factory { key_hit, id_hit, tex: tex.clone(), calls: RefCell::new(Vec::new()) }, tex)
}

/// Publishes the rule that looks a night texture up in the model's group first.
fn model_group_rule() -> impl Sized {
    crate::test_support::publish_rules(framework::extension::rules::RuleSet {
        night_texture_lookup: framework::extension::rules::NightLookup::ModelGroupThenId,
        ..Default::default()
    })
}

fn day_info(group: u32) -> TextureBindingInfo {
    TextureBindingInfo { group, instance: DAY, ..Default::default() }
}

fn bat_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0x7ab5_0e44, group_id: BAT_GROUP, instance_id: NIGHT }
}

#[test]
fn maxis_day_texture_uses_only_the_original_id_lookup() {
    let _rules = crate::test_support::publish_rules(framework::extension::rules::RuleSet::default());
    // Base-game buildings: the day texture is keyed under 0x1abe787d, so only the id-based binding lookup runs.
    let (fac, tex) = factory(None, Some(NIGHT));
    let out = night_texture_binding(&fac, &day_info(0x1abe_787d), NIGHT);
    assert!(out.is_some());
    assert_eq!(out.as_deref(), Some(&tex[1]));
    assert_eq!(*fac.calls.borrow(), ["id"]);
}

#[test]
fn unkeyed_day_texture_uses_only_the_original_id_lookup() {
    let _rules = crate::test_support::publish_rules(framework::extension::rules::RuleSet::default());
    // Group 0 = a binding without a key (dynamic texture): the original path, a miss stays a miss.
    let (fac, _) = factory(None, None);
    let out = night_texture_binding(&fac, &day_info(0), NIGHT);
    assert!(out.is_none());
    assert_eq!(*fac.calls.borrow(), ["id"]);
}

#[test]
fn custom_bat_night_texture_is_found_in_the_model_group() {
    let _rules = model_group_rule();
    // The BAT's night FSH lives in its own group; the Mac 1.1.638 id lookup misses it.
    let (fac, tex) = factory(Some(bat_key()), None);
    let out = night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT);
    assert!(out.is_some());
    assert_eq!(out.as_deref(), Some(&tex[0]));
    assert_eq!(*fac.calls.borrow(), ["key"]);
}

#[test]
fn custom_bat_own_group_wins_over_a_maxis_instance_clash() {
    let _rules = model_group_rule();
    // A base-game texture with the same instance must not replace the BAT's own night texture.
    let (fac, tex) = factory(Some(bat_key()), Some(NIGHT));
    let out = night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT);
    assert!(out.is_some());
    assert_eq!(out.as_deref(), Some(&tex[0]));
    assert_eq!(*fac.calls.borrow(), ["key"]);
}

#[test]
fn custom_bat_falls_back_to_the_maxis_group() {
    let _rules = model_group_rule();
    // The Mac community workaround (night FSH copied into 0x1abe787d) keeps working.
    let (fac, tex) = factory(None, Some(NIGHT));
    let out = night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT);
    assert!(out.is_some());
    assert_eq!(out.as_deref(), Some(&tex[1]));
    assert_eq!(*fac.calls.borrow(), ["key", "id"]);
}

#[test]
fn custom_bat_without_night_texture_stays_dark() {
    let _rules = model_group_rule();
    let (fac, _) = factory(None, None);
    let out = night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT);
    assert!(out.is_none());
    assert_eq!(*fac.calls.borrow(), ["key", "id"]);
}

/// Behaviour: with the default rules, a custom BAT's night texture is looked up by id only, so the one in the
/// model's group is not found. Why: the original (Mac 1.1.638) lit-state effect uses only the single-id lookup,
/// whose key is the base-game group.
#[test]
fn with_the_default_rules_a_custom_bat_uses_only_the_id_lookup() {
    let _rules = crate::test_support::publish_rules(framework::extension::rules::RuleSet::default());
    let (fac, _) = factory(Some(bat_key()), None);
    let out = night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT);
    assert!(out.is_none());
    assert_eq!(*fac.calls.borrow(), ["id"]);
}

/// Behaviour: the published rule `night_texture_lookup = ModelGroupThenId` looks a
/// custom BAT's night texture up in its model's group first, while a base-game day texture keeps the id-only lookup;
/// with the default rule (`IdOnly`) the custom BAT's night texture is looked up by id only.
/// Why: a mod picks the lookup through the rule values, and with no mod the
/// lookup is the original's.
#[test]
fn the_night_lookup_rule_looks_in_the_model_group_first() {
    use framework::extension::rules::{NightLookup, RuleSet};
    {
        let _rules = crate::test_support::publish_rules(RuleSet {
            night_texture_lookup: NightLookup::ModelGroupThenId,
            ..RuleSet::default()
        });
        let (fac, tex) = factory(Some(bat_key()), None);
        let out = night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT);
        assert_eq!(out.as_deref(), Some(&tex[0]));
        assert_eq!(*fac.calls.borrow(), ["key"]);
        let (fac, _) = factory(None, Some(NIGHT));
        assert!(night_texture_binding(&fac, &day_info(0x1abe_787d), NIGHT).is_some());
        assert_eq!(*fac.calls.borrow(), ["id"], "a base-game day texture keeps the id-only lookup");
    }
    let _rules = crate::test_support::publish_rules(RuleSet::default());
    let (fac, _) = factory(Some(bat_key()), None);
    assert!(night_texture_binding(&fac, &day_info(BAT_GROUP), NIGHT).is_none());
    assert_eq!(*fac.calls.borrow(), ["id"]);
}
