//! Tests of code carved out of avenue (step 3a) that need the app's own objects (the real Application,
//! Preferences, the platform, a city filter): they stay in avenue and reach the moved code
//! through its crate. Each file names the module it tests.

mod city_prop_manager_f13;
mod render_config_rule_manager_city_detail_auto;
mod render_glyph_texture_manager;
