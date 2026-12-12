//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

// Each test file declares the shared helper modules it uses, so in this one-binary harness a helper file is
// loaded once per test file that needs it.
#![allow(clippy::duplicate_mod)]

#[path = "blt.rs"]
mod blt;
#[path = "blt_object.rs"]
mod blt_object;
#[path = "blt_shade.rs"]
mod blt_shade;
#[path = "buffer_edges.rs"]
mod buffer_edges;
#[path = "buffer_shapes.rs"]
mod buffer_shapes;
#[path = "cas_parity.rs"]
mod cas_parity;
#[path = "colorspace.rs"]
mod colorspace;
#[path = "compositor_gpu.rs"]
mod compositor_gpu;
#[path = "depth_ao.rs"]
mod depth_ao;
#[path = "draw_font.rs"]
mod draw_font;
#[path = "draw_soft_edges.rs"]
mod draw_soft_edges;
#[path = "driver_batching.rs"]
mod driver_batching;
#[path = "driver_gpu.rs"]
mod driver_gpu;
#[path = "driver_hidpi.rs"]
mod driver_hidpi;
#[path = "font.rs"]
mod font;
#[path = "font_ft.rs"]
mod font_ft;
#[path = "font_text.rs"]
mod font_text;
#[path = "gs_flow.rs"]
mod gs_flow;
#[path = "gs_lifecycle.rs"]
mod gs_lifecycle;
#[path = "gs_load_drivers.rs"]
mod gs_load_drivers;
#[path = "hd_scale.rs"]
mod hd_scale;
#[path = "hd_simgl.rs"]
mod hd_simgl;
#[path = "mod_shaders.rs"]
mod mod_shaders;
#[path = "pipeline_real.rs"]
mod pipeline_real;
#[path = "real_ui_image.rs"]
mod real_ui_image;
#[path = "rzdraw.rs"]
mod rzdraw;
#[path = "static_scene.rs"]
mod static_scene;
#[path = "submit_coalescing.rs"]
mod submit_coalescing;

/// The alpha tables (`graphic::blt::tables`) are the process's: every test file that sets them takes
/// this one turn (a lock per file would let two files reset each other's tables).
pub fn alpha_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &["draw_common/mod", "font_support/mod"];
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
