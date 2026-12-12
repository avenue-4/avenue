//! The engine's decision sites with a booted mod: each site is read through the reader the game itself calls
//! (`av_sim::extension`, `av_networks`, `av_terrain`), which asks the running mods through `framework::extension::decide`.

use super::*;

use avenue_mod_api::DecisionSite;

/// The sites the test mod answers, each with a value the game would never give for the arguments below.
const SITES: [DecisionSite; 9] = [
    DecisionSite::PortStageSwap,
    DecisionSite::GrowthSideBonus,
    DecisionSite::GrowthReplaceOccupied,
    DecisionSite::PriorRebuildCell,
    DecisionSite::AccidentFirstCheck,
    DecisionSite::AccidentProbability,
    DecisionSite::BridgeObstruction,
    DecisionSite::IntersectionTabStep,
    DecisionSite::ThumbnailRowEnd,
];

/// The chance the test mod answers for any accident.
const MOVED_PROBABILITY: f32 = 0.75;
/// The rule the test mod steps to on any rule key.
const MOVED_RULE: u32 = 77;

/// A code mod that answers every site of [`SITES`] against the game: a yes/no site flipped, the accident chance
/// [`MOVED_PROBABILITY`], the rule key step [`MOVED_RULE`], the thumbnail row end the terrain's last vertex row (the
/// second argument), so a large city's far rows stay in its region thumbnail.
struct SiteMover;

impl avenue_mod_api::Hooks for SiteMover {
    fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
        r.decide(&SITES);
    }

    fn decide(&self, site: DecisionSite, args: [i64; 4], current: i64) -> i64 {
        match site {
            DecisionSite::AccidentProbability => i64::from(MOVED_PROBABILITY.to_bits()),
            DecisionSite::IntersectionTabStep => i64::from(MOVED_RULE),
            DecisionSite::ThumbnailRowEnd => args[1],
            _ => i64::from(current == 0),
        }
    }
}

/// What the game's readers answer for one fixed set of arguments, site by site in [`SITES`] order.
#[derive(Debug, PartialEq)]
struct Readings {
    port_stage_swap_retires: bool,
    growth_side_bonus: bool,
    growth_replace_occupied: bool,
    prior_rebuild_tunnel_cell: bool,
    accident_first_check_arms: bool,
    accident_probability: f32,
    bridge_piece_obstructs: bool,
    rule_key_step: Option<u32>,
    thumbnail_row_end: i32,
}

fn read_sites() -> Readings {
    Readings {
        port_stage_swap_retires: av_sim::extension::port_stage_swap_retires(0x1000, 0x2000, 2),
        growth_side_bonus: av_sim::extension::growth_side_bonus(1, 1.0, 0.0, 0.0),
        growth_replace_occupied: av_sim::extension::growth_replace_occupied(0b001, || 0b100),
        prior_rebuild_tunnel_cell: av_sim::extension::prior_rebuild_tunnel_cell(3, 4, 2),
        accident_first_check_arms: av_sim::extension::accident_first_check_arms(|| (800, 600)),
        accident_probability: av_sim::extension::accident_probability(0.25, 800, 600),
        bridge_piece_obstructs: av_networks::network_tool::bridge_piece_obstructs(true, true),
        rule_key_step: av_networks::view_input_control_network_intx_tool::fold_rule_key_step(1, 5, 9, Some(6)),
        // A thumbnail pass whose frustum ends at row 40 of a terrain of 257 vertex rows, starting at row 3.
        thumbnail_row_end: av_terrain::terrain_view3_d::thumbnail_row_end(40, 257, 3, 40),
    }
}

/// The game's own answers for the arguments of [`read_sites`].
const ORIGINAL: Readings = Readings {
    port_stage_swap_retires: false,
    growth_side_bonus: true,
    growth_replace_occupied: true,
    prior_rebuild_tunnel_cell: true,
    accident_first_check_arms: false,
    accident_probability: 0.25,
    bridge_piece_obstructs: true,
    rule_key_step: Some(6),
    thumbnail_row_end: 40,
};

/// Behaviour: with no mod every site reader gives the game's answer; once a code mod answering the nine sites
/// boots, each reader gives the mod's answer; with the engine hooks released (an isolated run) every reader gives the
/// game's answer again. Why: a decision site is supported only if the game's own reader, not a test handler, carries
/// a mod's answer; and a released session must leave the original game.
#[test]
fn a_booted_mod_moves_every_engine_decision_site_and_release_restores_the_game() {
    let _turn = decide_turn();
    release_engine_hooks();
    assert_eq!(read_sites(), ORIGINAL, "no mod: the game's answers");

    let dir = tempfile::tempdir().unwrap();
    let text = format!(
        "id = \"site_mover\"\nname = \"site mover\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n\
         [native]\nbuild = \"{}\"\n",
        env!("CARGO_PKG_VERSION")
    );
    let manifest: &'static str = Box::leak(text.into_boxed_str());
    let linked = || {
        vec![Linked {
            locales: &[],
            manifest,
            entry: || avenue_mod_api::NativeMod {
                api: avenue_mod_api::API,
                create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(SiteMover) },
            },
        }]
    };
    let paths = ModPaths { mods_dir: dir.path().join("Mods"), settings_dir: dir.path().join("Settings") };
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths.clone()),
        linked: linked(),
        build: env!("CARGO_PKG_VERSION").into(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    mods.set_enabled("site_mover", true).unwrap();
    mods.set_trusted("site_mover", true).unwrap();
    drop(mods);
    let _ = boot_with(linked(), Ok(paths));
    let moved = read_sites();
    site::uninstall();
    release_engine_hooks();
    let released = read_sites();

    let expected = Readings {
        port_stage_swap_retires: true,
        growth_side_bonus: false,
        growth_replace_occupied: false,
        prior_rebuild_tunnel_cell: false,
        accident_first_check_arms: true,
        accident_probability: MOVED_PROBABILITY,
        bridge_piece_obstructs: false,
        rule_key_step: Some(MOVED_RULE),
        thumbnail_row_end: 257,
    };
    assert_eq!(moved, expected, "the booted mod answers every site through the game's reader");
    assert_eq!(released, ORIGINAL, "released: the game's answers again");
}
