//! Thin glue over existing callees; no driver logic lives here.
//! `InitScripts` and the Lua C-function bindings first query the Lua-side interface by its ID, then run their body.
//! `Shutdown` removes the child entry for interface 1 from the registry, removes the tickable registration held at `this + 8` with kind `0xc0`, then closes and releases the handle it holds.
//! `LinkControllerTemplates` links the concrete templates in the order their bodies run.
use super::tests_import_readers::FakeLua;
use super::*;

/// Records every registry and tick-manager call of the shutdown in one ordered list.
type Calls = Rc<RefCell<Vec<String>>>;

/// A registry that records the address of the entry it is asked to remove.
struct Gdr(Calls);
impl Object for Gdr {}
impl FakeGameDataRegistryInterface for Gdr {
    fn remove_child_entry(&self, owner: Option<&Rc<dyn Object>>) -> bool {
        let addr = owner.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize);
        self.0.borrow_mut().push(format!("RemoveChildEntry({addr})"));
        true
    }
}

/// A tick manager that records the target address and kind of every removal.
struct Atm(Calls);
impl Object for Atm {}
impl FakeAnimationTickManagerInterface for Atm {
    fn remove_tickable_object(&self, target: Option<&framework::message2::TargetRef>, kind: u32) -> bool {
        let addr = target.map_or(0, |t| Rc::as_ptr(t).cast::<()>() as usize);
        self.0.borrow_mut().push(format!("RemoveTickableObject({addr},{kind:#x})"));
        true
    }
}

#[test]
fn init_scripts_registers_the_extensions_then_the_globals() {
    let fake = FakeLua::new("0,0");
    let s = AutomataScriptSystem::new();
    *s.lua.borrow_mut() = Some(fake.clone() as Rc<dyn LuaInterface>);
    assert!(s.init_scripts());
    assert_eq!(
        *fake.log.borrow(),
        "Register(print) Register(_dofile_from_resource) PushNumber(1) SetGlobal(_IN_GAME) PushNumber(1) \
             SetGlobal(_FINAL_RELEASE) PushNumber(1) SetGlobal(_MASTER_RELEASE) PushNil SetGlobal(_BETA_BUILD) \
             PushNil SetGlobal(_MASTER_DEBUG) "
    );
    // The registered functions find their cISCLua through L[-1] (the installed resolver) and run
    // SCLuaHelp's bodies: print reads GetTop and "tostring"; dofile with GetTop 0 pushes nil.
    let fns = fake.registered.borrow().clone();
    let f2 = fake.clone();
    ctx().set_sclua_of_state_statics(Some(Rc::new(move |_: *mut av_iface::lua_State| {
        Some(f2.clone() as Rc<dyn LuaInterface>)
    })));
    fake.log.borrow_mut().clear();
    // SAFETY: `fns[0]` is the registered `lua_CFunction`; it ignores the state pointer here because the resolver installed above finds the fake Lua.
    let r0 = unsafe { fns[0](std::ptr::null_mut()) };
    // SAFETY: as above for `fns[1]`.
    let r1 = unsafe { fns[1](std::ptr::null_mut()) };
    ctx().set_sclua_of_state_statics(None);
    assert_eq!((r0, r1), (0, 1));
    assert_eq!(*fake.log.borrow(), "GetTop=0 GetGlobal(tostring) GetTop=0 PushNil ");
    // No framework: the class-object lookup has nothing to ask (the handle stays null).
    assert!(gzcom_create_sclua().is_none());
}

#[test]
fn shutdown_unregisters_then_closes() {
    let calls = Calls::default();
    let g2 = Rc::new(Gdr(calls.clone()));
    let a2 = Rc::new(Atm(calls.clone()));
    ctx().add_service_face_any(
        SERVICE_GAME_DATA_REGISTRY,
        IID_GAME_DATA_REGISTRY,
        g2 as Rc<dyn GameDataRegistryInterface>,
    );
    ctx().add_service_face_any(
        ::av_lib::sl_accessor::SID_ANIMATION_TICK_MANAGER,
        ::av_lib::sl_accessor::IID_ANIMATION_TICK_MANAGER,
        a2 as Rc<dyn AnimationTickManagerInterface>,
    );
    let s = AutomataScriptSystem::new();
    let me = Rc::as_ptr(&s).cast::<()>() as usize;

    let lua = FakeLua::new("");
    s.put_initialized(true);
    *s.lua.borrow_mut() = Some(lua.clone() as Rc<dyn LuaInterface>);
    assert!(s.shutdown());
    assert_eq!(*calls.borrow(), [format!("RemoveChildEntry({me})"), format!("RemoveTickableObject({me},0xc0)")]);
    calls.borrow_mut().clear();
    assert_eq!(*lua.log.borrow(), "Close ");
    assert!(s.lua.borrow().is_none() && !s.initialized());
    // Not initialized: true at once.
    assert!(s.shutdown());
    assert!(calls.borrow().is_empty());
    // Without the framework's lookup the GDR and SL::ATM are null: only the Lua part.
    ctx().clear_services();
    assert!(gdr_service().is_none());
    s.put_initialized(true);
    assert!(s.shutdown());
    assert!(calls.borrow().is_empty());
}

#[test]
fn link_controller_templates_fills_the_group_ids() {
    let s = AutomataScriptSystem::new();
    s.create_default_occupant_groups();
    let ta = s.create_controller_template(&EngineString::from_str("ta"), CONTROLLER_TYPE_LINKED_B).unwrap();
    let tg = s.create_controller_template(&EngineString::from_str("tg"), CONTROLLER_TYPE_LINKED_A).unwrap();
    let Some(crate::automata_controller::ControllerTemplateExt::Attractor(a)) = ta.ext.as_ref() else {
        panic!("attractor template")
    };
    let Some(crate::automata_controller::ControllerTemplateExt::Generator(g)) = tg.ext.as_ref() else {
        panic!("generator template")
    };
    a.groups.borrow_mut().push(99);
    for n in ["vehicle", "nothere", "vehicle"] {
        a.group_names.borrow_mut().push(EngineString::from_str(n));
    }
    g.group_names.borrow_mut().push(EngineString::from_str("pedestrian"));
    // The templates stay shared (as when the occupant groups hold them).
    assert!(s.link_controller_templates());
    let id = |n: &str| s.get_automata_group_by_name(&EngineString::from_str(n)).map(|g| g.group_id.get());
    let want_a: Vec<u32> = [id("vehicle"), id("nothere"), id("vehicle")].into_iter().flatten().collect();
    assert_eq!(*a.groups.borrow(), want_a);
    assert_eq!(*a.groups.borrow(), vec![0x4002, 0x4002]);
    assert_eq!(*g.groups.borrow(), id("pedestrian").into_iter().collect::<Vec<_>>());
    assert!(a.group_names.borrow().is_empty() && g.group_names.borrow().is_empty());
}
