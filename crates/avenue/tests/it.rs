//! Every integration test of avenue in one binary (autotests = false in Cargo.toml): each test binary
//! links all of avenue, so 25 binaries meant 25 links of the biggest crate. A new tests/<name>.rs must be
//! added below; `every_test_file_is_listed` fails otherwise.

#[path = "app_core.rs"]
mod app_core;
#[path = "automata_scripts_real.rs"]
mod automata_scripts_real;
#[path = "boot.rs"]
mod boot;
#[path = "classes_net_real.rs"]
mod classes_net_real;
#[path = "com_directors.rs"]
mod com_directors;
#[path = "ctrl_font.rs"]
mod ctrl_font;
#[path = "db_segment_f11.rs"]
mod db_segment_f11;
#[path = "dialog_win_procs.rs"]
mod dialog_win_procs;
#[path = "ime_services.rs"]
mod ime_services;
#[path = "lighting_real.rs"]
mod lighting_real;
#[path = "network_rules_real.rs"]
mod network_rules_real;
#[path = "pre_init.rs"]
mod pre_init;
#[path = "registries.rs"]
mod registries;
#[path = "res_back_f11.rs"]
mod res_back_f11;
#[path = "res_plugin_count.rs"]
mod res_plugin_count;
#[path = "res_real.rs"]
mod res_real;
#[path = "route_proof.rs"]
mod route_proof;
#[path = "services.rs"]
mod services;
#[path = "skeleton.rs"]
mod skeleton;
#[path = "sl.rs"]
mod sl;
#[path = "support_evidence.rs"]
mod support_evidence;
#[path = "support_sites.rs"]
mod support_sites;
#[path = "tutorial_signpost.rs"]
mod tutorial_signpost;
#[path = "win_app_splash.rs"]
mod win_app_splash;
#[path = "www_service.rs"]
mod www_service;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let manifest = include_str!("../Cargo.toml");
    let dir = "tests";
    for e in std::fs::read_dir(dir).unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        // A file Cargo.toml builds as its own `[[test]]` target is not a module of this one.
        if let Some(stem) = name.strip_suffix(".rs")
            && stem != "it"
            && !manifest.contains(&format!("path = \"tests/{name}\""))
        {
            assert!(src.contains(&format!("mod {stem};")), "tests/{name} is not listed in tests/it.rs");
        }
    }
}
