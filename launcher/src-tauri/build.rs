// The release-address rules, shared with the launcher's own tests.
#[path = "src/release_urls.rs"]
mod release_urls;

fn main() {
    // Build-time sources and keys (`registry.rs`, `updates.rs`); a change rebuilds the launcher.
    for var in [
        "AVENUE_REGISTRY_URL",
        "AVENUE_ENGINE_MANIFEST_URL",
        "AVENUE_ENGINE_PUBKEY",
        "AVENUE_LAUNCHER_UPDATE_URL",
        "AVENUE_UPDATER_PUBKEY",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    // A release that would fetch its updates or mods over plain HTTP, or from a placeholder host, fails here rather
    // than on the players' machines. Debug builds (and the `test-http` test builds) may use a local plain-HTTP server.
    let release = std::env::var("PROFILE").is_ok_and(|p| p == "release");
    if release && std::env::var_os("CARGO_FEATURE_TEST_HTTP").is_none() {
        let problems: Vec<String> = release_urls::RELEASE_URL_VARS
            .iter()
            .filter_map(|var| std::env::var(var).ok().and_then(|url| release_urls::release_url_problem(var, &url)))
            .collect();
        if !problems.is_empty() {
            for p in &problems {
                eprintln!("error: {p}");
            }
            std::process::exit(1);
        }
    }
    tauri_build::build();
}
