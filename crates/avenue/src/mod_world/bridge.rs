//! This exists only in Avenue: the network tool's far-abutment seam
//! ([`av_networks::extension_hooks::register_bridge_far_abutment_hook`]) answered by the mods' `BridgeFarAbutment`.
//!
//! The engine describes the steps from the first one its walk tests to the last dragged one; the mods see a span
//! whose first step is the one before (the near side, dry) and answer an index into it. The step heights are not
//! metres yet: a step's water is 1 when one of its cells has water and 0 otherwise, its ground and altitude are 0, and
//! it obstructs when it is not a regular step or something is in the way of a bridge.

use av_networks::extension_hooks::{BridgeStepFacts, FarAbutmentQuery};
use avenue_mod_api::{BridgeSpanEvent, BridgeStep};

/// The far-abutment hook the engine calls: `None` (the game's walk) when no mod answers, `Some(None)` (no bridge) for
/// an answer the drag cannot hold, else the engine step of the mod's answer.
pub(crate) fn far_abutment_hook(query: &FarAbutmentQuery<'_>) -> Option<Option<u32>> {
    let answer = av_mods::site::bridge_far_abutment(|| span_of(query))?;
    Some(engine_step(query, answer))
}

/// The mods' view of the drag: `steps[0]` is the dry step before `start` (the near side), `steps[i]` is engine step
/// `start - 1 + i`.
fn span_of(query: &FarAbutmentQuery<'_>) -> BridgeSpanEvent {
    let near = BridgeStep { alt: 0.0, ground: 0.0, water: 0.0, obstructs: false };
    BridgeSpanEvent { steps: std::iter::once(near).chain(query.steps.iter().map(step_of)).collect() }
}

/// One engine step as the mods see it (see the module comment for the synthetic heights).
fn step_of(facts: &BridgeStepFacts) -> BridgeStep {
    BridgeStep {
        alt: 0.0,
        ground: 0.0,
        water: if facts.water { 1.0 } else { 0.0 },
        obstructs: !(facts.regular && facts.good_for_bridge),
    }
}

/// The mods' answer `g` as an engine step, `start - 1 + g`. `None` (no bridge) when it is not a step of
/// `start..start + len`, or when a step from `start` to it is not regular or fails the bridge edge-type test: the span
/// does not carry these two facts, and the game never bridges over such a step.
fn engine_step(query: &FarAbutmentQuery<'_>, g: u32) -> Option<u32> {
    let offset = usize::try_from(g).ok()?.checked_sub(1)?;
    let walked = query.steps.get(..=offset)?;
    if !walked.iter().all(|f| f.regular && f.edge_types_ok) {
        return None;
    }
    query.start.checked_add(u32::try_from(offset).ok()?)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use av_mods::site::{self, Session};
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
    use avenue_mod_api::{API, Hook, Hooks, NativeMod, Registrar, SimView};

    use super::*;

    /// A reference guest's far abutment rule, copied as it is: past the first wet step, the first dry step holds the
    /// far end; something in the way of a wet step that cannot hold an abutment refuses the span.
    fn reference_far_abutment(span: &BridgeSpanEvent) -> Option<u32> {
        let wet = |step: &BridgeStep| step.water > step.ground;
        let steps = &span.steps;
        let last = steps.len().checked_sub(1)?;
        let holds_abutment = |s: usize| !wet(&steps[s]) || s + 1 == last;
        let start = (1..steps.len()).find(|&s| wet(&steps[s]))?;
        for (s, step) in steps.iter().enumerate().skip(start) {
            if step.obstructs && !holds_abutment(s) {
                return None;
            }
            if !wet(step) {
                let far = if s == last { s - 1 } else { s };
                return u32::try_from(far).ok();
            }
        }
        None
    }

    /// A regular step, wet or dry, clear or with something in the way, passing the edge types.
    fn step(water: bool, clear: bool) -> BridgeStepFacts {
        BridgeStepFacts { regular: true, good_for_bridge: clear, edge_types_ok: true, water }
    }

    /// The four drags of the network tool's far-abutment tests (`av-networks` `tests_bridges.rs`): one-cell steps on
    /// row 0, water in steps 2..=4, walked from step 3, `valid` dragged steps and a road at x = `road`; a step is in
    /// the way when the road is on it or next to it.
    fn drag(valid: u32, road: Option<u32>) -> Vec<BridgeStepFacts> {
        (3..valid).map(|s| step((2..=4).contains(&s), !road.is_some_and(|x| x.abs_diff(s) <= 1))).collect()
    }

    /// Behaviour: for the network tool's four drags, the reference guest's answer over the span comes back as the far
    /// abutment the shore fix puts there: steps 4, 5, 5, 4. Why: the span starts one step before the walk, so an
    /// off-by-one in either direction moves every bridge.
    #[test]
    fn span_and_answer_round_trip_the_step_index() {
        let found: Vec<Option<u32>> = [(6, None), (7, None), (7, Some(6)), (6, Some(5))]
            .into_iter()
            .map(|(valid, road)| {
                let steps = drag(valid, road);
                let query = FarAbutmentQuery { start: 3, network_type: 0, steps: &steps };
                reference_far_abutment(&span_of(&query)).and_then(|g| engine_step(&query, g))
            })
            .collect();
        assert_eq!(found, [Some(4), Some(5), Some(5), Some(4)]);
    }

    /// Behaviour: an answer the drag cannot hold places no bridge: the near side, a step past the drag, and a step
    /// whose walk crosses a step that is not regular or fails the edge types. Why: the span does not show those two
    /// facts, and the game never bridges over such a step.
    #[test]
    fn an_answer_the_drag_cannot_hold_places_no_bridge() {
        let steps = [step(true, true), step(false, true), step(false, true)];
        let query = FarAbutmentQuery { start: 3, network_type: 0, steps: &steps };
        assert_eq!((engine_step(&query, 1), engine_step(&query, 3)), (Some(3), Some(5)));
        assert_eq!((engine_step(&query, 0), engine_step(&query, 4)), (None, None));
        let mut bent = steps;
        bent[1].regular = false;
        let query = FarAbutmentQuery { start: 3, network_type: 0, steps: &bent };
        assert_eq!((engine_step(&query, 1), engine_step(&query, 2)), (Some(3), None));
        let mut crossed = steps;
        crossed[0].edge_types_ok = false;
        let query = FarAbutmentQuery { start: 3, network_type: 0, steps: &crossed };
        assert_eq!(engine_step(&query, 2), None);
        // The span: the dry near side, then each step's water flag; a step that is not regular obstructs.
        let span = span_of(&FarAbutmentQuery { start: 3, network_type: 0, steps: &bent });
        let flags: Vec<(f32, bool)> = span.steps.iter().map(|s| (s.water, s.obstructs)).collect();
        assert_eq!(flags, [(0.0, false), (1.0, false), (0.0, true), (0.0, false)]);
    }

    /// Answers with the reference guest.
    #[derive(Default)]
    struct Shore;

    impl Hooks for Shore {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::BridgeFarAbutment);
        }
        fn bridge_far_abutment(&self, _view: &dyn SimView, e: &BridgeSpanEvent) -> Option<u32> {
            reference_far_abutment(e)
        }
    }

    /// Listens and leaves every drag to the game.
    #[derive(Default)]
    struct Declines;

    impl Hooks for Declines {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::BridgeFarAbutment);
        }
    }

    fn entry<H: Hooks + Default + 'static>() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } }
    }

    /// Installs the native mod `id` of hooks `H`, on and trusted, on this thread's site.
    fn install<H: Hooks + Default + 'static>(dir: &Path, id: &str) {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n[native]\nbuild = \
             \"test\"\n"
        );
        let manifest: &'static str = Box::leak(text.into_boxed_str());
        let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new(id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { locales: &[], manifest, entry: entry::<H> }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        assert!(mods.is_running(id), "{:?}", mods.problems());
        site::install(Session { mods, world: Box::new(crate::mod_world::CityWorld) });
    }

    /// Behaviour: through the site, a mod's answer becomes the engine's far abutment, a declining mod and a session
    /// without the mod leave the game's walk. Why: `None` from every mod must keep the original game's bridge.
    #[test]
    fn a_declining_mod_leaves_the_game_walk() {
        let _turn = crate::mod_boot::decide_turn();
        let steps = drag(7, None);
        let query = FarAbutmentQuery { start: 3, network_type: 0, steps: &steps };
        site::uninstall();
        assert_eq!(far_abutment_hook(&query), None, "no session");
        let dir = tempfile::tempdir().expect("a temp folder");
        install::<Shore>(dir.path(), "shore");
        let answered = far_abutment_hook(&query);
        site::uninstall();
        install::<Declines>(&dir.path().join("b"), "declines");
        let declined = far_abutment_hook(&query);
        site::uninstall();
        assert_eq!((answered, declined), (Some(Some(5)), None));
    }
}
