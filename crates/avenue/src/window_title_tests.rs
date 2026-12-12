//! The title of the game window.

/// Behaviour: the game window is titled "Avenue 4 Rust Edition v<version> (build <n>)", the version being the
/// `avenue` package's and the build number [`crate::BUILD_NUMBER`]. Why: the window, the Dock and the task switcher
/// show the product's own name, the release the player runs and which build of it (the number goes up with each
/// round of fixes and improvements, so a report names the exact build); no trademark of the original game.
#[test]
fn the_window_title_names_avenue_its_version_and_its_build() {
    assert_eq!(crate::BUILD_NUMBER, 5);
    // The version is the package's, so a release bumps it in one place (Cargo.toml) and not here too.
    assert!(crate::window_title().starts_with("Avenue 4 Rust Edition v"), "{}", crate::window_title());
    assert_eq!(
        crate::window_title(),
        format!("Avenue 4 Rust Edition v{} (build {})", env!("CARGO_PKG_VERSION"), crate::BUILD_NUMBER)
    );
}
