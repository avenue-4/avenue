//! Checks these LUA extension functions against a reference harness: `LUAExtension_random_chance`, `reward_instance_count`, `unlock_reward_building`, `get_reward_building_state`, `is_tutorial`, `nd_cancel` and `combine_guids`.
//! The harness uses a fake Lua interface that answers from a queue and logs each call, fake instance, civic building sim, the game and city interfaces, and a real random generator seeded by its seed function.
//! The cLUAExtensionsCollector is checked against the global LUA extensions list that static initialisation builds.
//! Log translations used before comparing (divergences are documented in `advice_api.rs`):
//! - "ToUserTag(-1)" is read as "ToUserData(-1)=1", because the port takes the subject from `ToUserData` ([`user_tag_subject`]).
//! - `HasLandmark` and `GetLandmarkCount` are stubbed in the driver to return "id == lmid ? 1 / cnt : 0"; the port uses the real city planning advisor with the map {lmid: cnt}.
//! - The message box is stubbed in the driver to log its title and text. The port has no window manager, so it panics, and the test logs the box's constants instead.
#![allow(clippy::all)]

use ::av_advisors::advice_api::*;

/// The first access to the global LUA extensions runs the static initialisers once: 38 entries from the advice API module, then 9 from the advice API UI module, both before main.
/// `global_init` alone resets the vector to the 38 entries, clearing it and then running the collector.
#[test]
fn r_o0_03b_g_lua_extenst_once() {
    let n = with_g_lua_extensions(|v| v.len());
    assert_eq!(n, 38 + 9);
    with_g_lua_extensions(|v| v.truncate(3));
    assert_eq!(with_g_lua_extensions(|v| v.len()), 3);
    global_init();
    assert_eq!(with_g_lua_extensions(|v| v.len()), 38);
}
