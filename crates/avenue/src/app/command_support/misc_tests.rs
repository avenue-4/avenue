use super::*;
use crate::ids::{IID_IGZCOMMANDSERVER, IID_IGZMESSAGESERVER2, SID_COMMAND_SERVER, SID_MESSAGE_SERVER2};
use av_lib::command_support::{CommandSystemSupport, MISC_COMMANDS};
use framework::message2::{Message2, MessageRef, MessageServer2, StandardMessage};

/// The command server and message server 2 the boot registers, fresh.
fn services() -> (Rc<av_lib::command::CommandServerImpl>, Rc<MessageServer2>) {
    av_iface::prelude::ctx().clear_services();
    let ms2 = MessageServer2::new();
    av_iface::prelude::ctx().add_service_face_any(
        SID_MESSAGE_SERVER2,
        IID_IGZMESSAGESERVER2,
        ms2.clone() as Rc<dyn MessageServer2Interface>,
    );
    let ms2c = ms2.clone();
    let cs =
        av_lib::command::CommandServerImpl::new(Rc::new(move || Some(ms2c.clone() as Rc<dyn MessageServer2Interface>)));
    assert!(cs.init());
    av_iface::prelude::ctx().add_service_face_any(
        SID_COMMAND_SERVER,
        IID_IGZCOMMANDSERVER,
        cs.clone() as Rc<dyn CommandServerReg>,
    );
    (cs, ms2)
}

/// new + `AddRef` + Init against the real command server and message server 2: the ref count
/// is 1, the 35 commands are registered, and a command sent through the command server
/// (`GetRandomInteger` 5..5, the Message2CommandDispatcherMessage path) reaches `DoMessage`
/// and answers 5. Shutdown unregisters the first 33 and leaves `GetOccupantCount` and
/// `GetMemInfo` (the original's bug).
#[test]
fn misc_support_registers_answers_commands_and_shuts_down() {
    let (cs, _ms2) = services();
    let misc = new_misc_command_support();
    assert_eq!(misc.ref_count_cell().get(), 1);
    assert!(misc.init());
    let reg = |id: u32| {
        let mut name = EngineString::new();
        cs.get_command_info(id, &mut name, None) && !name.as_str().is_empty()
    };
    for (id, name) in MISC_COMMANDS {
        let mut n = EngineString::new();
        assert!(cs.get_command_info(id, &mut n, None), "{name}");
        assert_eq!(n.as_str(), name);
    }
    let out = cs.create_command_parameter_set();
    let r = cs.execute_command("GetRandomInteger 5 5", u32::MAX, Some(&out));
    assert_eq!(r, 0, "status");
    let mut v = 0u32;
    out.index(0).expect("result 0").get_val_uint32(&mut v);
    assert_eq!(v, 5);
    assert!(misc.shutdown());
    assert!(!reg(MISC_COMMANDS[0].0));
    assert!(!reg(MISC_COMMANDS[32].0));
    assert!(reg(MISC_COMMANDS[33].0), "GetOccupantCount stays registered");
    assert!(reg(MISC_COMMANDS[34].0), "GetMemInfo stays registered");
    av_iface::prelude::ctx().clear_services();
}

/// `WaitForMessage2` through the command server adds the notification for the waited type; a
/// plain message of that type (no command face, no parameter sets) then reaches `DoMessage`
/// without touching the sets and moves the name to "arrived"; the next Wait answers 0 and
/// removes the entry.
#[test]
fn waited_plain_message_arrives_without_parameter_sets() {
    let (cs, ms2) = services();
    let misc = new_misc_command_support();
    assert!(misc.init());
    let out = cs.create_command_parameter_set();
    assert_eq!(cs.execute_command("WaitForMessage2 0x1234 \"me\"", u32::MAX, Some(&out)), 1);
    assert!(misc.wait_infos.borrow().contains_key(&0x1234));
    let plain = StandardMessage::new();
    plain.set_type(0x1234);
    plain.set_data(1, 0xdead_beef);
    ms2.message_send(&(plain as MessageRef));
    let st = misc.wait_infos.borrow()[&0x1234].received.iter().cloned().collect::<Vec<_>>();
    assert_eq!(st, vec!["me".to_string()]);
    assert_eq!(cs.execute_command("WaitForMessage2 0x1234 \"me\"", u32::MAX, Some(&out)), 0);
    assert!(!misc.wait_infos.borrow().contains_key(&0x1234));
    assert!(misc.shutdown());
    av_iface::prelude::ctx().clear_services();
}

/// The framework face: command server and message server from the registry, no Lua server
/// when none is registered, the Win-only slots None.
#[test]
fn framework_face_looks_services_up() {
    let (_cs, _ms2) = services();
    let fw = MiscCommandFramework;
    assert!(fw.get_command_server().is_some());
    assert!(fw.get_message_server2().is_some());
    assert!(fw.get_lua_script_server().is_none());
    assert!(fw.get_win_mgr().is_none());
    assert!(fw.get_canvas().is_none());
    assert!(fw.get_graphic_system2().is_none());
    av_iface::prelude::ctx().clear_services();
    assert!(fw.get_command_server().is_none());
}

/// The Lua face with the server free (direct calls) and borrowed (the running-script
/// accessors; `RunScript`* answer -1 instead of a second borrow).
#[test]
fn lua_face_free_and_borrowed() {
    let server = Rc::new(RefCell::new(LuaScriptServer::new()));
    let face = LuaServerFace(server.clone());
    assert_eq!(face.get_current_running_script_id(), -1);
    // Not initialised: no interpreter, RunScriptString answers -1.
    assert_eq!(
        face.run_script_string(&EngineString::from_str("x = 1"), &EngineString::new(), &EngineString::new()),
        -1
    );
    // A missing file: ReadFileIntoString fails, 0.
    assert_eq!(face.run_script_file(&EngineString::from_str("/nonexistent/sc4port/x.lua"), &EngineString::new()), 0);
    face.set_script_auto_yield_enabled(7, true);
    let held = server.borrow_mut();
    assert_eq!(face.get_current_running_script_id(), -1);
    assert_eq!(
        face.run_script_string(&EngineString::from_str("x = 1"), &EngineString::new(), &EngineString::new()),
        -1
    );
    assert_eq!(face.run_script_file(&EngineString::from_str("x.lua"), &EngineString::new()), -1);
    face.set_script_auto_yield_enabled(7, true);
    drop(held);
}
