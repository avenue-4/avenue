//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

// Each test file declares the shared helper modules it uses, so in this one-binary harness a helper file is
// loaded once per test file that needs it.
#![allow(clippy::duplicate_mod)]

#[path = "codec_resilience.rs"]
mod codec_resilience;
#[path = "core_behaviour.rs"]
mod core_behaviour;
#[path = "crc24.rs"]
mod crc24;
#[path = "datasource_real.rs"]
mod datasource_real;
#[path = "engine_real.rs"]
mod engine_real;
#[path = "file_player_real.rs"]
mod file_player_real;
#[path = "freshness_edges.rs"]
mod freshness_edges;
#[path = "freshness_player.rs"]
mod freshness_player;
#[path = "freshness_scores.rs"]
mod freshness_scores;
#[path = "freshness_tables.rs"]
mod freshness_tables;
#[path = "hitman_game_sems.rs"]
mod hitman_game_sems;
#[path = "hitman_real.rs"]
mod hitman_real;
#[path = "hitman_tables.rs"]
mod hitman_tables;
#[path = "hitman_vm.rs"]
mod hitman_vm;
#[path = "hitman_vm_edges.rs"]
mod hitman_vm_edges;
#[path = "hitres_real.rs"]
mod hitres_real;
#[path = "hitres_roundtrip.rs"]
mod hitres_roundtrip;
#[path = "mixer_edges.rs"]
mod mixer_edges;
#[path = "radio_edges.rs"]
mod radio_edges;
#[path = "radio_playlist.rs"]
mod radio_playlist;
#[path = "radio_real_data.rs"]
mod radio_real_data;
#[path = "radio_runtime.rs"]
mod radio_runtime;
#[path = "radio_select.rs"]
mod radio_select;
#[path = "tables_binary.rs"]
mod tables_binary;
#[path = "utalk_codec.rs"]
mod utalk_codec;
#[path = "xa_decoder.rs"]
mod xa_decoder;
#[path = "xa_vs_ffmpeg.rs"]
mod xa_vs_ffmpeg;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &["hitman_common"];
    for e in std::fs::read_dir("tests").unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        if let Some(stem) = name.strip_suffix(".rs")
            && stem != "it"
            && !helpers.contains(&stem)
        {
            assert!(src.contains(&format!("mod {stem};")), "tests/{name} is not listed in tests/it.rs");
        }
    }
}
