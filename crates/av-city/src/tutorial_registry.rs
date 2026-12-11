//! Registry state, 56 bytes stored inline in the app struct: a map from `EngineString` to lists of items, a map from `int` to `EngineString`, and the Lua interface handle.
//!
//! Init reads the Lua table `tutorial_registry` from `tutorial_registry.lua` through the Lua wrapper interface, which wraps the Lua 5 interpreter. The Lua script server's interpreter is provided by the service in `app/services.rs`, and the table walk lives in the advisor system.

/// LuaScriptServerInterface (SysServPtr<LuaScriptServerInterface, 0x4bd10129, 0x4bd10133>).
pub const SID_LUA_SCRIPT_SERVER: u32 = 0x4bd10133;
pub const IID_IGZLUASCRIPTSERVER: u32 = 0x4bd10129;

/// The registry type itself is `av_iface::AppTutorialRegistry`, which other crates read through the app's accessor. This module provides its Init.
pub use av_iface::AppTutorialRegistry as TutorialRegistry;

/// `init` is called by app init after window setup. If no Lua interface is held yet, it looks up the system service (returns false if absent), gets the Lua handle from the script server (returns false if null), then queries that handle for the Lua interface and stores it. It returns false if that query fails.
/// The rest of the setup, loading the `tutorial_registry` table, is done by `av_advisors::advisor_system::tutorial_registry_init`.
pub fn init(registry: &TutorialRegistry) -> bool {
    if registry.lua.borrow().is_none() {
        let server = av_iface::prelude::ctx().try_lua_script_server();
        let Some(server) = server else { return false };
        let Some(lua) = server.borrow().lua_object() else { return false };
        // The interface lookup (cISCLua) through the interpreter's Rc (cSCLua answers only there).
        let Some(sclua) = framework::object::role::<dyn av_iface::LuaInterface, _>(&lua) else {
            return false;
        };
        *registry.lua.borrow_mut() = Some(sclua);
    }
    ::av_advisors::advisor_system::tutorial_registry_init(registry)
}
