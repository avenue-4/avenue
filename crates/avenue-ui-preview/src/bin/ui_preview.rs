//! The standalone HUD preview: `cargo run -p avenue-ui-preview --bin ui-preview -- --help`.

fn main() {
    std::process::exit(avenue_ui_preview::cli::main_legacy(std::env::args()));
}
