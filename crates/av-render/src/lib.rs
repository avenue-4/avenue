//! av_render: the city renderer of `SimCity` 4:
//! Render3D, `ViewUtilities`, CameraControlImpl, LightingManager, ModelMaker (with its
//! utilities and background loader), ModelSort, RenderProperties, the glyph texture
//! manager, the animation coordinator and tick manager, ConfigRuleManager and the rule parser.
//! Carved out of `avenue` (docs/ARCHITECTURE-TARGET.md §1.2, §11.1 S3): the module paths are the
//! ones it had there, and `avenue` re-exports them.
//!
//! The calls it made into the app (`sl`, CmdLine) go through the static-class slot
//! `ctx().app_statics()` ([`app_statics`]); `rz`, `ids` and `iface` moved to `av_api`. Two helpers
//! the city and the views share came along: Timer ([`timer`]) and the occupant filter COM
//! macro (now the one `av_lib::occupant_filter_com!`).

pub mod app_statics;
pub mod timer;

pub mod animation_coordinator;
pub mod animation_tick_manager;
pub mod camera_control;
pub mod config_rule_manager;
pub mod free_camera;
pub mod glyph_texture_manager;
pub mod horizon_rules;
pub mod lighting_manager;
pub mod model_background_loader;
pub mod model_maker;
pub mod model_maker_utils;
pub mod model_sort;
pub mod port_zoom_perf;
pub mod region_scene;
pub mod render_3d;
pub mod render_properties;
pub mod rule_parser;
mod thread_state;
pub mod view_utilities;

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static TERRAIN_VERTICES: Mutex<()> = Mutex::new(());

    /// Serializes the unit tests that install, resize or read the terrain view's vertex vectors
    /// (`S_POINTS`, `S_WATER_POINTS`). Those two live in process-wide statics while the rest of the
    /// terrain view's geometry is per thread, so two such tests on parallel test threads would swap
    /// or reallocate each other's vertices and index them with their own terrain size. Hold the
    /// guard for the whole test, before any terrain geometry is installed.
    pub(crate) fn terrain_vertices_turn() -> MutexGuard<'static, ()> {
        TERRAIN_VERTICES.lock().unwrap_or_else(PoisonError::into_inner)
    }

    static RULES: Mutex<()> = Mutex::new(());

    /// Rule values published for one test: the published snapshot is one per process, so the tests that publish (or
    /// pin the original) take turns, and the original comes back when the guard drops.
    pub(crate) struct PublishedRules {
        _turn: MutexGuard<'static, ()>,
    }

    impl Drop for PublishedRules {
        fn drop(&mut self) {
            framework::extension::rules::reset();
        }
    }

    /// Publishes the rules of a drawn region horizon (a city backdrop) until the guard drops.
    pub(crate) fn horizon_on() -> PublishedRules {
        publish_rules(framework::extension::RuleSet { city_backdrop: true, ..Default::default() })
    }

    /// Publishes `rules` until the guard drops.
    pub(crate) fn publish_rules(rules: framework::extension::RuleSet) -> PublishedRules {
        let turn = RULES.lock().unwrap_or_else(PoisonError::into_inner);
        framework::extension::rules::publish(rules);
        PublishedRules { _turn: turn }
    }
}
