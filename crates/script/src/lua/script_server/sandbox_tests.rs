//! The script server's own Lua state is sandboxed like every other game Lua state.
use super::*;
use crate::lua::command_generator::ParameterSet;

struct NoCommands;
impl CommandServer for NoCommands {
    fn execute_command(&self, _: u32, _: &ParameterSet, _: &mut ParameterSet) -> i32 {
        0
    }
    fn register_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
    fn unregister_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
}

/// Without `AVENUE_LUA_IO`, scripts the server runs cannot reach files, processes, the debug library or binary chunks.
#[test]
fn server_state_has_no_io_os_debug_or_require() {
    if std::env::var_os("AVENUE_LUA_IO").is_some() {
        return;
    }
    let mut s = LuaScriptServer::new();
    assert!(s.init(Some(Rc::new(NoCommands))));
    let guard = s.lua().expect("lua state");
    let main = guard.main_thread();
    let check = "assert(io == nil, 'io'); assert(os == nil, 'os'); assert(debug == nil, 'debug'); assert(require == nil, 'require')\n\
                 assert(loadfile == nil, 'loadfile'); assert(dofile == nil, 'dofile')\n\
                 local f, e = loadstring(string.char(27) .. 'Lua')\n\
                 assert(f == nil and e ~= nil, 'binary chunk')\n\
                 assert(loadstring('return 1')() == 1, 'source')";
    assert_eq!(main.do_string(check), 0);
}
