//! Runs `ExecuteScripts` against the retail automata scripts package (`SimCity_1.dat`).

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_automata::automata_scripts::{AUTOMATA_SCRIPT_PACKAGE_GROUP, AutomataScriptSystem};
use av_iface::LuaInterface;
use av_iface::gz::{PersistDBSegment, PersistResourceManagerInterface};
use av_lib::lua_help::{K_LUA_SCRIPT_TYPE, LuaHelp};
use persist::iface::{IID_IGZ_PERSIST_RESOURCE_FACTORY, PersistResourceFactory};

mod common;

fn game_data() -> Option<std::path::PathBuf> {
    common::game_data_dir().map(|d| d.join("SimCity_1.dat"))
}

/// Persistent resource manager over `SimCity_1.dat`, using the binary resource factory (CLSID `0x0a63df8c`, type `0xca63e2a3`), which is the first factory registered during resource setup.
fn install_sp_rm() -> Option<Rc<dyn PersistResourceManagerInterface>> {
    let path = game_data()?;
    let seg = avenue::db_segment::DBSegmentPackedFile::new();
    let seg: Rc<dyn PersistDBSegment> = seg;
    assert!(seg.init());
    seg.set_path(&framework::EngineString::from_str(path.to_str()?));
    assert!(seg.open(true, false), "open SimCity_1.dat");
    let rm = persist::resource_manager::PersistResourceManagerImpl::new();
    let rm: Rc<dyn PersistResourceManagerInterface> = rm;
    assert!(rm.register_db_segment(&seg));
    let obj = avenue::com::classes_misc::create_binary_resource_factory();
    let f: Rc<dyn PersistResourceFactory> = framework::object::RoleLookup::role::<dyn PersistResourceFactory>(
        &std::rc::Rc::<dyn av_iface::Object>::from(obj),
    )
    .expect("cIGZPersistResourceFactory");
    let _ = IID_IGZ_PERSIST_RESOURCE_FACTORY;
    assert!(rm.register_object_factory(0x0a63df8c, K_LUA_SCRIPT_TYPE, Some(&f)));
    ctx().set_rm(Some(rm.clone()));
    // `L[-1]->the interface lookup (cISCLua)` of the registered extensions (`ctx().sclua_of_state_statics()`, set in avenue::app::statics).
    ctx().set_sclua_of_state_statics(Some(Rc::new(|l: *mut av_iface::lua_State| {
        ::av_lua::lua::Lua::of_state(l.cast::<std::ffi::c_void>()).map(|s| s as Rc<dyn LuaInterface>)
    })));
    Some(rm)
}

/// Behaviour: `ExecuteScripts` finds the automata package, imports its templates and groups, and every Import* leaves the Lua stack at the depth it started (top 0; 1 after `ImportTrackBuildingGroups`).
/// `ExecuteScripts` loads the package scripts using group `0x4a5e8f3f` with flag 0. Each Import* ends with an unconditional pop of one slot, which balances the `SCLuaTableRef(lua, name)` push only when the global table exists.
/// Why: with the previous group `0x4a5e093f` no package was found, so each Import* popped a slot below the stack base and later pushes wrote below the Lua stack allocation, causing the intermittent SIGBUS.
#[test]
fn execute_scripts_loads_the_retail_automata_package_with_a_balanced_stack() {
    let Some(_rm) = install_sp_rm() else {
        eprintln!("SimCity_1.dat missing: skipped");
        return;
    };
    let clamps = script::lua::core::settop_clamp_count();
    let lua = ::av_lua::lua::Lua::new();
    assert!(lua.open_lua5(126));
    let lua: Rc<dyn LuaInterface> = lua;

    // ExecuteScripts' body up to the Close, with the top checked after each step.
    let s = AutomataScriptSystem::new();
    *s.lua.borrow_mut() = Some(lua.clone());
    assert!(s.init_scripts());
    assert_eq!(lua.get_top(), 0, "InitScripts");
    assert_eq!(LuaHelp::load_package_scripts(&*lua, AUTOMATA_SCRIPT_PACKAGE_GROUP, 0), 0, "every package runs");
    assert_eq!(lua.get_top(), 0, "LoadPackageScripts");
    for (name, f) in [
        (
            "ImportAttractorTemplates",
            AutomataScriptSystem::import_attractor_templates as fn(&AutomataScriptSystem) -> bool,
        ),
        ("ImportGeneratorTemplates", AutomataScriptSystem::import_generator_templates),
        ("ImportAutomataGroups", AutomataScriptSystem::import_automata_groups),
        ("ImportOccupantGroups", AutomataScriptSystem::import_occupant_groups),
        ("LinkControllerTemplates", AutomataScriptSystem::link_controller_templates),
        ("LinkOccupantGroups", AutomataScriptSystem::link_occupant_groups),
        ("ImportDriveCommandKeyMap", AutomataScriptSystem::import_drive_command_key_map),
        ("ImportTrackBuildingGroups", AutomataScriptSystem::import_track_building_groups),
    ] {
        f(&s);
        // `ImportTrackBuildingGroups` has no pop after its loop, so the "track_buildings" table stays on the stack; Close frees it.
        let want = i32::from(name == "ImportTrackBuildingGroups");
        assert_eq!(lua.get_top(), want, "{name}: the original's stack after it");
    }
    assert!(!s.controller_templates.borrow().is_empty(), "attractor/generator templates imported");
    assert!(!s.automata_groups.borrow().is_empty(), "automata groups imported");
    assert_eq!(script::lua::core::settop_clamp_count(), clamps, "no pop went under the stack base");

    // The whole ExecuteScripts (it closes its cISCLua at the end) on a fresh system.
    let s2 = AutomataScriptSystem::new();
    let lua2 = ::av_lua::lua::Lua::new();
    assert!(lua2.open_lua5(126));
    *s2.lua.borrow_mut() = Some(lua2 as Rc<dyn LuaInterface>);
    assert!(s2.execute_scripts());
    assert!(s2.lua.borrow().is_none(), "+0x28 released");
    assert!(!s2.controller_templates.borrow().is_empty());
    assert_eq!(script::lua::core::settop_clamp_count(), clamps, "no pop went under the stack base");
    ctx().set_rm(None);
    ctx().set_sclua_of_state_statics(None);
}
