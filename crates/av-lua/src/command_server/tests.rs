//! Exercises the script server's generator against the command server implementation. Its init registers the server, so commands registered on it appear in the app's registry, run through `ExecuteCommand` when called from Lua, and disappear once unregistered.
use std::cell::RefCell;
use std::rc::Rc;

use super::GameCommandServer;
use av_iface::CommandParameterSetInterface;
use av_iface::sl::{CommandDispatcher, CommandServerInterface};
use av_lib::command::CommandServerImpl;
use script::lua::{CommandServer, LuaScriptServer};

/// A dispatcher that records the ids and the first parameter, and answers status 0 with one
/// result (7.0).
#[derive(Default)]
struct Recorder {
    calls: RefCell<Vec<(u32, f64)>>,
}
impl CommandDispatcher for Recorder {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn execute_command(
        &self,
        id: u32,
        params: Option<Rc<dyn CommandParameterSetInterface>>,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32 {
        let p0 = params.and_then(|p| p.get_parameter(0)).map_or(-1.0, |v| v.get_val_float64_2());
        self.calls.borrow_mut().push((id, p0));
        let o = output.expect("the generator passes a result set");
        let v = av_lib::property::VariantCom::new();
        av_iface::VariantInterface::set_val_float64(&v, 7.0);
        o.set_parameter(0, &v);
        o.set_status_parameter_value(0);
        0
    }
}

fn eval(s: &LuaScriptServer, expr: &str) -> String {
    let lua = s.lua().unwrap();
    let m = lua.main_thread();
    assert_eq!(m.do_string(&format!("__r = tostring({expr})")), 0, "{expr}");
    m.get_global("__r");
    let v = m.to_string(-1).unwrap();
    m.pop(1);
    v
}

#[test]
fn app_follows_the_command_server() {
    let cs = CommandServerImpl::new(Rc::new(|| None));
    assert!(cs.init());
    let rec = Rc::new(Recorder::default());
    cs.set_command_dispatcher(Some(rec.clone() as Rc<dyn CommandDispatcher>));
    let mut s = LuaScriptServer::new();
    let face = Rc::new(GameCommandServer::new(cs.clone() as Rc<dyn CommandServerInterface>));
    assert!(s.init(Some(face.clone() as Rc<dyn CommandServer>)));
    assert_eq!(eval(&s, "type(sc4app)"), "table");
    assert_eq!(eval(&s, "sc4app.PlaceZone"), "nil");

    // A command registered after Init appears as a function and reaches ExecuteCommand.
    assert!(cs.register_command(0x4a1c5a5e, "PlaceZone", Some("grp")));
    assert_eq!(eval(&s, "type(sc4app.PlaceZone)"), "function");
    let id = s.run_script_string("st, r = sc4app.PlaceZone(3, 'abc', true)", "t", "");
    assert!(id > 0);
    s.on_tick();
    assert_eq!(*rec.calls.borrow(), vec![(0x4a1c5a5e, 3.0)]);
    assert_eq!(eval(&s, "st"), "0");
    assert_eq!(eval(&s, "r"), "7");

    // Commands added and removed later appear and vanish.
    assert!(cs.register_command(0x1234, "GameDelay", None));
    assert_eq!(eval(&s, "type(sc4app.GameDelay)"), "function");
    assert!(cs.unregister_command(0x4a1c5a5e));
    assert_eq!(eval(&s, "sc4app.PlaceZone"), "nil");
    assert_eq!(eval(&s, "type(sc4app.GameDelay)"), "function");

    // Shutdown unregisters the generator: the server no longer reaches it.
    assert!(s.shutdown());
    assert!(face.faces.borrow().is_empty());
    assert!(cs.register_command(0x5678, "Later", None));
}

/// A dispatcher that records the type and text of each argument, and answers one result of each kind a command can
/// give: string, bool, signed integer, unsigned integer array, character and pointer.
#[derive(Default)]
struct Typed {
    args: RefCell<Vec<(u32, String)>>,
}
impl CommandDispatcher for Typed {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn execute_command(
        &self,
        _id: u32,
        params: Option<Rc<dyn CommandParameterSetInterface>>,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32 {
        use av_iface::{EngineString, VariantInterface};
        let params = params.expect("the generator passes its arguments");
        let mut id = params.get_first_parameter_id();
        while id != u32::MAX {
            let v = params.get_parameter(id).expect("an argument");
            let mut text = EngineString::new();
            v.get_val_string(&mut text);
            self.args.borrow_mut().push((v.get_type(), text.as_str().to_owned()));
            id = params.get_next_parameter_id(id);
        }
        let o = output.expect("the generator passes a result set");
        let new = av_lib::property::VariantCom::new;
        let s = new();
        s.set_val_string(&EngineString::from_str("Timbuktu"));
        o.set_parameter(0, &s);
        let b = new();
        b.set_val_bool(true);
        o.set_parameter(1, &b);
        let i = new();
        i.set_val_sint32(-5);
        o.set_parameter(2, &i);
        let a = new();
        let words = [7u32, 9];
        a.ref_uint32_2(words.as_ptr(), 2);
        o.set_parameter(3, &a);
        let c = new();
        c.set_val_char(65);
        o.set_parameter(4, &c);
        let p = new();
        p.set_val_void_ptr(std::ptr::null_mut());
        o.set_parameter(5, &p);
        o.set_status_parameter_value(0);
        0
    }
}

/// Behaviour: a script's string and boolean arguments reach the command as a string and a bool; the command's
/// results come back as the generator's switch pushes them: a string, a boolean, numbers for the integer and
/// character types, and the text of anything else (an array, a pointer). Why: `from_com` used to turn every type
/// from 12 to 17 into a number, so a pointer result reached the script as a number where the game gives its text.
#[test]
fn command_arguments_and_results_keep_their_kinds() {
    let cs = CommandServerImpl::new(Rc::new(|| None));
    assert!(cs.init());
    let typed = Rc::new(Typed::default());
    cs.set_command_dispatcher(Some(typed.clone() as Rc<dyn CommandDispatcher>));
    let mut s = LuaScriptServer::new();
    let face = Rc::new(GameCommandServer::new(cs.clone() as Rc<dyn CommandServerInterface>));
    assert!(s.init(Some(face as Rc<dyn CommandServer>)));
    assert!(cs.register_command(0x4a1c_5a5f, "Typed", None));
    assert!(s.run_script_string("st, a, b, c, d, e, f = sc4app.Typed(3, 'abc', true)", "t", "") > 0);
    s.on_tick();
    let args = typed.args.borrow().clone();
    let kinds: Vec<u32> = args.iter().map(|(t, _)| *t).collect();
    assert_eq!(kinds, [11, 0x800e, 1], "float64, string, bool");
    assert_eq!(args[1].1, "abc");
    assert_eq!(eval(&s, "type(a) .. ':' .. a"), "string:Timbuktu");
    assert_eq!(eval(&s, "b == true"), "true");
    assert_eq!(eval(&s, "type(c) .. ':' .. c"), "number:-5");
    assert_eq!(eval(&s, "type(d)"), "string", "an array comes back as its text");
    assert_eq!(eval(&s, "type(e) .. ':' .. e"), "number:65");
    assert_eq!(eval(&s, "type(f)"), "string", "a pointer comes back as its text");
    assert!(s.shutdown());
}
