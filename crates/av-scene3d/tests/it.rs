//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

#[path = "behaviour_model.rs"]
mod behaviour_model;
#[path = "behaviour_texture.rs"]
mod behaviour_texture;
#[path = "geometry.rs"]
mod geometry;
#[path = "material_manager.rs"]
mod material_manager;
#[path = "mesh_builder.rs"]
mod mesh_builder;
#[path = "model_instance.rs"]
mod model_instance;
#[path = "res_com.rs"]
mod res_com;
#[path = "sprite_anim.rs"]
mod sprite_anim;
#[path = "texture_utilities.rs"]
mod texture_utilities;
#[path = "triangle_iterator.rs"]
mod triangle_iterator;
#[path = "utilities.rs"]
mod utilities;
#[path = "zoom_texture_pool.rs"]
mod zoom_texture_pool;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &["../examples/s3d_viewer/draw_context"];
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
