use avenue_mod_api::testing::{TestHost, TestRegistrar};
use avenue_mod_api::{Date, Hook, Hooks, TickEvent};

use super::{PASSES, Template};

/// Runs `passes` ticks of the template on `host`, all on the same date.
fn run(template: &Template, host: &mut TestHost, passes: u32) {
    for _ in 0..passes {
        let mut event = TickEvent { date: Date { day_number: 42, day: 3, month: 4, year: 2001 }, speed: 1 };
        template.tick(host, &mut event);
    }
}

/// Behaviour: the template subscribes to the tick and declares no setting in code.
/// Why: `mod.toml` is the only place a setting is declared; the game serves `report_every` from it, and a second
/// declaration in `register()` only repeats it (and warns when the two differ).
#[test]
fn the_setting_lives_only_in_the_manifest() {
    let registrar = TestRegistrar::of(&Template::default());
    assert_eq!(registrar.hooks(), [Hook::Tick]);
    assert!(registrar.settings().is_empty(), "{:?}", registrar.settings());
    assert!(include_str!("../mod.toml").contains("[settings.report_every]"));
}

/// Behaviour: every `report_every` passes the template logs one line, with the word of the player's language.
/// Why: the template shows how a mod reads a setting and a locale string (`SimView::text`) at run time.
#[test]
fn the_log_line_reads_its_word_from_the_locale() {
    let template = Template::default();
    let mut host = TestHost::new();
    host.set_i64("report_every", 100).set_text("passes", "passagens da simulação");
    run(&template, &mut host, 99);
    assert!(host.logs().is_empty(), "{:?}", host.logs());
    run(&template, &mut host, 101);
    assert_eq!(host.logs(), ["100 passagens da simulação, day number 42", "200 passagens da simulação, day number 42"]);
}

/// Behaviour: on a game that has no text for the key (one before API 1.1), the line has the English word, and an
/// unset `report_every` means its default of 1000.
#[test]
fn without_a_locale_text_the_english_word_is_logged() {
    let template = Template::default();
    let mut host = TestHost::new();
    run(&template, &mut host, 1000);
    assert_eq!(host.logs(), ["1000 simulation passes, day number 42"]);
}

/// Behaviour: the code's fallback word is the `passes` text of `locales/en.toml` (its `[strings]` table stays
/// commented out until the template moves to API 1.1).
/// Why: English is every locale's fallback, so the line reads the same whether the game answers the text or not.
#[test]
fn the_english_locale_holds_the_fallback_word() {
    let english = include_str!("../locales/en.toml");
    let line = english
        .lines()
        .map(|line| line.trim_start_matches("# "))
        .find(|line| line.starts_with("passes = "))
        .expect("en.toml has the passes string");
    assert_eq!(line, format!("passes = \"{PASSES}\""));
}
