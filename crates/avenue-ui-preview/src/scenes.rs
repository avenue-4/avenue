//! Named moments of play: a state, the elements clicked to get there, the text typed and the time waited after.
//!
//! A scene starts from the sample city ([`PreviewCityState::sample`]) with the mods at their defaults, changes it
//! with its `setup`, then plays its [`Step`]s through the real HUD: clicks go through the backend's hit-test and the
//! calls they make change the state the way the game would. So `--scene all` shows every screen a theme author has
//! to check, each reached the way a player reaches it.

use avenue_ui::UiCall;
use avenue_ui::call::{CityMode, GameCommand};
use serde_json::json;

use crate::api::SceneInfo;
use crate::mods::ModCatalog;
use crate::state::{PreviewCityState, SAMPLE_CITY, city, region};

/// One thing a scene does through the HUD.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Clicks the first element matching a CSS selector, at its middle.
    Click(&'static str),
    /// Moves the pointer to the middle of the first element matching a CSS selector.
    Hover(&'static str),
    /// Types text, one character at a time, into the field that has the keyboard.
    Type(&'static str),
    /// Lets time pass, in seconds (jobs finish, tooltips come up).
    Wait(f32),
}

/// A moment of play.
#[derive(Clone, Copy, Debug)]
pub struct Scene {
    pub name: &'static str,
    /// Other names it answers to.
    pub aliases: &'static [&'static str],
    pub title: &'static str,
    /// Changes the sample state before the HUD is shown.
    pub setup: fn(&mut PreviewCityState, &mut dyn ModCatalog),
    /// What is then done through the HUD, in order.
    pub steps: &'static [Step],
}

/// The keys that open the options window from the city.
const OPTIONS: [Step; 2] = [Step::Click(".k[data-key=options]"), Step::Click(".options-pop button:nth-child(3)")];

/// The sample city as it is.
fn sample(_: &mut PreviewCityState, _: &mut dyn ModCatalog) {}

/// Runs one call of the HUD on the state, as a template would.
fn call(state: &mut PreviewCityState, mods: &mut dyn ModCatalog, call: &UiCall) {
    state.apply(call, mods);
}

fn unfounded(state: &mut PreviewCityState, _: &mut dyn ModCatalog) {
    city::unfound(state);
}

fn founded_god(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    call(state, mods, &UiCall::CitySetMode(CityMode::God));
}

fn mysim(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    call(state, mods, &UiCall::CitySetMode(CityMode::MySim));
}

fn vertical(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    call(state, mods, &UiCall::SettingsSet { id: "hudLayout".into(), value: json!("vertical") });
}

fn fps(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    call(state, mods, &UiCall::SettingsSet { id: "showFps".into(), value: json!(true) });
}

fn night(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    call(state, mods, &UiCall::GameCommand(GameCommand::DayNight));
}

fn query(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    call(state, mods, &UiCall::ToolSelect { kind: "query".into(), id: "query".into() });
    state.world_click(520.0, 260.0);
}

fn advisor_modal(state: &mut PreviewCityState, _: &mut dyn ModCatalog) {
    city::show_advisor_modal(state);
}

fn tutorial(state: &mut PreviewCityState, _: &mut dyn ModCatalog) {
    city::start_tutorial(state);
}

fn mod_ui(state: &mut PreviewCityState, _: &mut dyn ModCatalog) {
    city::add_sample_mod_ui(state);
}

fn the_region(state: &mut PreviewCityState, _: &mut dyn ModCatalog) {
    region::show_region(state);
}

fn giant_region(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    the_region(state, mods);
    state.set_large_city(true);
}

fn failing_giant_region(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    giant_region(state, mods);
    state.world.fail_next = true;
}

fn failing_region(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    the_region(state, mods);
    state.world.fail_next = true;
}

fn compat(state: &mut PreviewCityState, mods: &mut dyn ModCatalog) {
    the_region(state, mods);
    region::ask_compat(state, SAMPLE_CITY, mods);
}

/// Every scene, in the order `--scene all` draws them.
pub const SCENES: &[Scene] = &[
    Scene {
        name: "god-new",
        aliases: &["unfounded"],
        title: "God mode before the city is founded",
        setup: unfounded,
        steps: &[],
    },
    Scene {
        name: "god",
        aliases: &["god-founded"],
        title: "God mode in a founded city",
        setup: founded_god,
        steps: &[],
    },
    Scene { name: "mayor", aliases: &["city", "default"], title: "Mayor mode", setup: sample, steps: &[] },
    Scene { name: "mysim", aliases: &[], title: "MySim mode", setup: mysim, steps: &[] },
    Scene {
        name: "build-zones",
        aliases: &["build"],
        title: "The Zones build menu",
        setup: sample,
        steps: &[Step::Click(".key[data-key=zones]")],
    },
    Scene {
        name: "build-transport",
        aliases: &[],
        title: "The Transport build menu",
        setup: sample,
        steps: &[Step::Click(".key[data-key=transport]")],
    },
    Scene {
        name: "build-utilities",
        aliases: &[],
        title: "The Utilities build menu",
        setup: sample,
        steps: &[Step::Click(".key[data-key=utilities]")],
    },
    Scene {
        name: "build-civic",
        aliases: &[],
        title: "The Civic build menu",
        setup: sample,
        steps: &[Step::Click(".key[data-key=civic]")],
    },
    Scene {
        name: "build-landscape",
        aliases: &[],
        title: "The Landscape build menu",
        setup: sample,
        steps: &[Step::Click(".key[data-key=landscape]")],
    },
    Scene {
        name: "tool-active",
        aliases: &[],
        title: "A zoning tool picked from the menu",
        setup: sample,
        steps: &[Step::Click(".key[data-key=zones]"), Step::Click(".tray [data-item]")],
    },
    Scene {
        name: "tray-terraform",
        aliases: &[],
        title: "The Terraform tray before founding (a row that scrolls)",
        setup: unfounded,
        steps: &[Step::Click(".key[data-key=terraform]")],
    },
    Scene {
        name: "tray-disasters",
        aliases: &[],
        title: "The Disasters tray",
        setup: unfounded,
        steps: &[Step::Click(".key[data-key=disasters]")],
    },
    Scene {
        name: "tray-daynight",
        aliases: &[],
        title: "The Day and night tray",
        setup: unfounded,
        steps: &[Step::Click(".key[data-key=daynight]")],
    },
    Scene {
        name: "vertical",
        aliases: &["layout-vertical"],
        title: "The vertical layout",
        setup: vertical,
        steps: &[],
    },
    Scene {
        name: "vertical-zones",
        aliases: &[],
        title: "The vertical layout with the Zones menu open",
        setup: vertical,
        steps: &[Step::Click(".key[data-key=zones]")],
    },
    Scene {
        name: "tooltip",
        aliases: &[],
        title: "A key's tooltip after the pointer rests on it",
        setup: sample,
        steps: &[Step::Hover(".key[data-key=zones]"), Step::Wait(0.6)],
    },
    Scene { name: "query", aliases: &[], title: "The query card of a building", setup: query, steps: &[] },
    Scene {
        name: "budget",
        aliases: &[],
        title: "The budget window",
        setup: sample,
        steps: &[Step::Click(".key[data-key=budget]")],
    },
    Scene {
        name: "graphs",
        aliases: &[],
        title: "The graphs view",
        setup: sample,
        steps: &[Step::Click(".key[data-key=graphs]")],
    },
    Scene {
        name: "advisors",
        aliases: &[],
        title: "The advisors view",
        setup: sample,
        steps: &[Step::Click(".key[data-key=advisors]")],
    },
    Scene {
        name: "data-views",
        aliases: &["data"],
        title: "The data views",
        setup: sample,
        steps: &[Step::Click(".key[data-key=data]")],
    },
    Scene {
        name: "opinion",
        aliases: &[],
        title: "The city opinion polls",
        setup: sample,
        steps: &[Step::Click(".key[data-key=opinion]")],
    },
    Scene {
        name: "neighbors",
        aliases: &[],
        title: "The neighbours view",
        setup: sample,
        steps: &[Step::Click(".key[data-key=neighbors]")],
    },
    Scene {
        name: "demand",
        aliases: &[],
        title: "The detailed demand view",
        setup: sample,
        steps: &[Step::Click(".bar-end .rci")],
    },
    Scene {
        name: "modal-establish",
        aliases: &["modal", "establish"],
        title: "The Establish City question",
        setup: unfounded,
        steps: &[Step::Click("[data-key=establish]")],
    },
    Scene { name: "modal-advisor", aliases: &[], title: "An advisor's message box", setup: advisor_modal, steps: &[] },
    Scene { name: "tutorial", aliases: &[], title: "The tutorial window", setup: tutorial, steps: &[] },
    Scene {
        name: "mod-ui",
        aliases: &["mod-panel"],
        title: "A mod's toolbar key and its open panel",
        setup: mod_ui,
        steps: &[Step::Click(".key[data-key='traffic_tint/panel']")],
    },
    Scene {
        name: "compat-ask",
        aliases: &["compat"],
        title: "The save-compatibility question before a city is entered",
        setup: compat,
        steps: &[],
    },
    Scene {
        name: "compat-working",
        aliases: &[],
        title: "The region being backed up for compatibility",
        setup: compat,
        steps: &[Step::Click("[data-compat=backup]")],
    },
    Scene {
        name: "compat-done",
        aliases: &[],
        title: "The compatibility backup done",
        setup: compat,
        steps: &[Step::Click("[data-compat=backup]"), Step::Wait(1.2)],
    },
    Scene {
        name: "options-display",
        aliases: &["options"],
        title: "The options window: Display",
        setup: sample,
        steps: &[OPTIONS[0], OPTIONS[1], Step::Click(".win.options [data-tab=display]")],
    },
    Scene {
        name: "options-audio",
        aliases: &[],
        title: "The options window: Audio",
        setup: sample,
        steps: &[OPTIONS[0], OPTIONS[1], Step::Click(".win.options [data-tab=audio]")],
    },
    Scene {
        name: "options-game",
        aliases: &[],
        title: "The options window: Game",
        setup: sample,
        steps: &[OPTIONS[0], OPTIONS[1], Step::Click(".win.options [data-tab=game]")],
    },
    Scene {
        name: "options-mods",
        aliases: &["mods"],
        title: "The options window: Mods",
        setup: sample,
        steps: &[OPTIONS[0], OPTIONS[1], Step::Click(".win.options [data-tab=mods]")],
    },
    Scene {
        name: "options-mods-tint",
        aliases: &[],
        title: "The Mods tab on a mod with a pinned setting",
        setup: sample,
        steps: &[
            OPTIONS[0],
            OPTIONS[1],
            Step::Click(".win.options [data-tab=mods]"),
            Step::Click(".mod-list .mod-row[data-mod=traffic_tint]"),
        ],
    },
    Scene {
        name: "options-mods-typing",
        aliases: &[],
        title: "A quantity being typed into a mod setting",
        setup: sample,
        steps: &[
            OPTIONS[0],
            OPTIONS[1],
            Step::Click(".win.options [data-tab=mods]"),
            Step::Click(".mod-detail .field[data-setting='sample_a.interval'] .numbox"),
            Step::Type("45"),
        ],
    },
    Scene {
        name: "options-mods-console",
        aliases: &[],
        title: "The default HUD's own settings, switched to the vertical layout with the badge",
        setup: sample,
        steps: &[
            OPTIONS[0],
            OPTIONS[1],
            Step::Click(".win.options [data-tab=mods]"),
            Step::Click(".mod-list .mod-row[data-mod=sample_hud]"),
            Step::Click("[data-setting='sample_hud.hud_layout'] [data-value=\"1\"]"),
            Step::Click("[data-setting='sample_hud.show_fps']"),
        ],
    },
    Scene { name: "region", aliases: &[], title: "The region", setup: the_region, steps: &[] },
    Scene {
        name: "region-picked",
        aliases: &[],
        title: "A city of the region picked: its card",
        setup: the_region,
        steps: &[Step::Click("[data-city=big-city]")],
    },
    Scene {
        name: "region-giant-idle",
        aliases: &[],
        title: "The region while Giant City runs, before the player asks",
        setup: giant_region,
        steps: &[],
    },
    Scene {
        name: "mega-confirm",
        aliases: &["region-giant"],
        title: "The mega city conversion question",
        setup: giant_region,
        steps: &[Step::Click("[data-key=mega-city]")],
    },
    Scene {
        name: "region-giant-working",
        aliases: &[],
        title: "The region being converted to a mega city",
        setup: giant_region,
        steps: &[Step::Click("[data-key=mega-city]"), Step::Click("[data-key=mega-city-confirm]")],
    },
    Scene {
        name: "region-mega",
        aliases: &[],
        title: "A region converted to a mega city",
        setup: giant_region,
        steps: &[Step::Click("[data-key=mega-city]"), Step::Click("[data-key=mega-city-confirm]"), Step::Wait(2.0)],
    },
    Scene {
        name: "mega-error",
        aliases: &[],
        title: "A mega city conversion that failed",
        setup: failing_giant_region,
        steps: &[Step::Click("[data-key=mega-city]"), Step::Click("[data-key=mega-city-confirm]"), Step::Wait(2.0)],
    },
    Scene {
        name: "restore-list",
        aliases: &["region-restore", "restore"],
        title: "The region's backups to restore",
        setup: the_region,
        steps: &[Step::Click("[data-key=restore-backup]")],
    },
    Scene {
        name: "restore-confirm",
        aliases: &[],
        title: "The second question before a backup is restored",
        setup: the_region,
        steps: &[Step::Click("[data-key=restore-backup]"), Step::Click("[data-backup=b1]")],
    },
    Scene {
        name: "restore-working",
        aliases: &[],
        title: "A backup being restored",
        setup: the_region,
        steps: &[
            Step::Click("[data-key=restore-backup]"),
            Step::Click("[data-backup=b1]"),
            Step::Click("[data-key=restore-confirm]"),
        ],
    },
    Scene {
        name: "restore-error",
        aliases: &[],
        title: "A backup restore that failed",
        setup: failing_region,
        steps: &[
            Step::Click("[data-key=restore-backup]"),
            Step::Click("[data-backup=b1]"),
            Step::Click("[data-key=restore-confirm]"),
            Step::Wait(2.0),
        ],
    },
    Scene { name: "fps", aliases: &["fps-badge"], title: "The frame-rate badge", setup: fps, steps: &[] },
    Scene { name: "night", aliases: &[], title: "The HUD over the city at night", setup: night, steps: &[] },
];

/// The scene named `name`, by its name or one of its aliases.
#[must_use]
pub fn find(name: &str) -> Option<&'static Scene> {
    SCENES.iter().find(|scene| scene.name == name || scene.aliases.contains(&name))
}

/// Every scene's name, for messages that list them.
#[must_use]
pub fn names() -> String {
    SCENES.iter().map(|scene| scene.name).collect::<Vec<_>>().join(", ")
}

/// Every scene as `GET /api/scenes` lists them.
#[must_use]
pub fn infos() -> Vec<SceneInfo> {
    SCENES
        .iter()
        .map(|scene| SceneInfo {
            name: scene.name.to_owned(),
            aliases: scene.aliases.iter().map(|alias| (*alias).to_owned()).collect(),
            title: scene.title.to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{EngineApi, EngineConfig};
    use crate::engine::Engine;

    /// Names and aliases are unique, so a name never means two scenes.
    #[test]
    fn names_and_aliases_are_unique() {
        let mut all: Vec<&str> =
            SCENES.iter().flat_map(|s| std::iter::once(s.name).chain(s.aliases.iter().copied())).collect();
        let count = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), count);
        assert!(find("all").is_none(), "`all` is the command line's, not a scene");
    }

    /// The presets Track 0A names resolve, by name or alias.
    #[test]
    fn track_0a_preset_names_exist() {
        for name in [
            "god-new",
            "god",
            "mayor",
            "mysim",
            "build-zones",
            "tray-terraform",
            "tray-daynight",
            "vertical",
            "night",
            "fps",
            "options",
            "options-mods",
            "options-audio",
            "options-display",
            "region",
            "region-giant-idle",
            "region-giant",
            "region-restore",
            "compat",
            "modal",
            "budget",
            "advisors",
            "graphs",
            "mega-confirm",
        ] {
            assert!(find(name).is_some(), "{name}");
        }
        assert_eq!(find("region-giant").map(|s| s.name), Some("mega-confirm"));
        assert_eq!(infos().len(), SCENES.len());
    }

    /// Every scene shows without a theme problem and every one of its clicks finds its element, through the real
    /// Console theme; and each scene leaves the state its name promises.
    #[test]
    fn every_scene_renders_without_errors_and_reaches_its_state() {
        let mut engine = Engine::new(EngineConfig { width: 960, height: 600, ..EngineConfig::default() })
            .expect("the engine starts");
        for scene in SCENES {
            engine.select_scene(scene.name).expect("a known scene");
            engine.settle();
            let report = engine.scene_report();
            assert_eq!(report.name, scene.name);
            assert!(report.errors.is_empty(), "{}: {:?}", scene.name, report.errors);
            assert!(report.unmatched.is_empty(), "{}: {:?}", scene.name, report.unmatched);
            let frame = engine.frame();
            assert_eq!(frame.rgba.len(), 960 * 600 * 4, "{}", scene.name);
            let state = engine.state();
            let snapshot = &state.snapshot;
            match scene.name {
                "god-new" => assert!(!snapshot.city.established && snapshot.city.mode == "god"),
                "god" => assert!(snapshot.city.established && snapshot.city.mode == "god"),
                "mysim" => assert_eq!(snapshot.city.mode, "mysim"),
                "tool-active" => assert!(snapshot.active_tool.is_some()),
                "vertical" | "options-mods-console" => assert_eq!(snapshot.hud_layout, "vertical"),
                "fps" => assert!(snapshot.show_fps && !snapshot.fps_text.is_empty()),
                "night" => assert!(state.world.night),
                "query" => assert!(snapshot.query_target.is_some()),
                "modal-establish" | "modal-advisor" => assert!(snapshot.modal.is_some()),
                "tutorial" => assert!(snapshot.tutorial.is_some()),
                "compat-ask" | "compat-working" | "compat-done" => {
                    let phase = snapshot.compat.prompt.as_ref().map(|p| p.phase.as_str());
                    assert_eq!(phase, scene.name.strip_prefix("compat-"));
                }
                "region-picked" => assert!(snapshot.region.picked.is_some()),
                "mega-confirm" => assert!(snapshot.region.large_confirm_open),
                "region-giant-working" => assert!(snapshot.region.giant_working),
                "region-mega" => assert!(snapshot.region.is_large_city),
                "mega-error" => assert!(!snapshot.region.giant_error.is_empty()),
                "restore-list" => assert!(snapshot.region.restore_open),
                "restore-working" => assert!(snapshot.region.restore_working),
                "restore-error" => assert!(!snapshot.region.restore_error.is_empty()),
                _ => {}
            }
            if scene.name.starts_with("region") || scene.name.starts_with("restore") || scene.name.starts_with("mega") {
                assert_eq!(snapshot.scene, "region", "{}", scene.name);
            }
        }
    }

    /// The options window stands still: every tab puts it at the same place and size.
    #[test]
    fn options_window_stands_still() {
        let mut engine = Engine::new(EngineConfig { width: 1440, height: 900, ..EngineConfig::default() })
            .expect("the engine starts");
        let mut rects = Vec::new();
        for name in ["options-display", "options-audio", "options-game", "options-mods"] {
            engine.select_scene(name).unwrap();
            engine.settle();
            let window = engine.query(".win.options");
            assert_eq!(window.len(), 1, "{name}");
            rects.push(window[0].rect);
        }
        assert!(rects.windows(2).all(|pair| pair[0] == pair[1]), "{rects:?}");
        engine.select_scene("options-mods-typing").unwrap();
        let field = ".mod-detail .field[data-setting='sample_a.interval'] .numbox";
        assert_eq!(engine.query(&format!("{field}.on")).len(), 1, "the box has the keyboard");
        assert_eq!(engine.query(field)[0].text.trim(), "45");
        engine.select_scene("options-mods-tint").unwrap();
        assert_eq!(engine.query(".mod-list .mod-row.on[data-mod=traffic_tint]").len(), 1);
    }

    /// A window open over the city hides the advisors' faces, so their stand-ins are not drawn over it.
    #[test]
    fn open_window_hides_face_stand_ins() {
        let mut engine = Engine::new(EngineConfig { width: 1440, height: 900, ..EngineConfig::default() })
            .expect("the engine starts");
        engine.select_scene("options-mods").unwrap();
        engine.settle();
        let faces = engine.view_regions().into_iter().filter(|r| r.name.starts_with("advisor-face:")).count();
        assert_eq!(faces, 0);
    }
}
