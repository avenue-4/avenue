//! The command server the Lua script server supplies to its command generator. The generator's parameter sets are `ParameterSet` values here, but the command server takes command parameter sets, so values are copied into fresh parameter set objects before a command executes and the results are copied back afterwards, keyed by the same parameter ids. Scalar types and strings cross over. An array value crosses as an empty (type 0) variant, which no Lua argument produces, since the generator only pushes strings, numbers and booleans.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::sl::{CommandGeneratorInterface, CommandServerInterface};
use av_iface::{CommandParameterSetInterface, EngineString, VariantInterface};
use framework::VariantValue;
use script::lua::command_generator::{CommandGenerator, CommandServer, ParameterSet};

/// `SysServPtr<CommandServerInterface>` as the generator sees it, plus the CommandGeneratorInterface
/// faces it handed to that server (one per generator, so `UnregisterCommandGenerator` finds the
/// same object `RegisterCommandGenerator` inserted).
pub struct GameCommandServer {
    server: Rc<dyn CommandServerInterface>,
    faces: RefCell<Vec<(*const CommandGenerator, Rc<dyn CommandGeneratorInterface>)>>,
}

impl GameCommandServer {
    pub fn new(server: Rc<dyn CommandServerInterface>) -> Self {
        Self { server, faces: RefCell::new(Vec::new()) }
    }
}

/// The CommandGeneratorInterface face of a Lua5CommandGenerator (`this + 0x10`, the pointer its
/// Init passes to `RegisterCommandGenerator`). Its slots are the generator's own.
pub struct LuaCommandGeneratorFace(pub Rc<CommandGenerator>);

impl CommandGeneratorInterface for LuaCommandGeneratorFace {
    /// Initialisation takes no arguments and always succeeds, returning true.
    fn init(&self) -> bool {
        true
    }
    /// Shuts the generator down.
    fn shutdown(&self) -> bool {
        self.0.shutdown()
    }
    /// Called when a command is registered with the server. Receives its id, name and info.
    fn command_registered(&self, id: u32, name: &EngineString, info: &EngineString) -> bool {
        self.0.command_registered(id, name.as_str(), info.as_str())
    }
    /// Called when a command is unregistered. Only the id is used.
    fn command_unregistered(&self, id: u32, _name: &EngineString, _info: &EngineString) -> bool {
        self.0.command_unregistered(id)
    }
}

/// A VariantValue of the generator as a VariantInterface (see the module note).
fn to_com(v: &VariantValue) -> Rc<dyn VariantInterface> {
    let c: Rc<dyn VariantInterface> = av_lib::property::VariantCom::new().into_rc();
    match v {
        VariantValue::Bool(b) => {
            c.set_val_bool(*b);
        }
        VariantValue::Uint8(x) => {
            c.set_val_uint8(*x);
        }
        VariantValue::Uint32(x) => {
            c.set_val_uint32(*x);
        }
        VariantValue::Sint32(x) => {
            c.set_val_sint32(*x);
        }
        VariantValue::Sint64(x) => {
            c.set_val_sint64(*x);
        }
        VariantValue::Float64(x) => c.set_val_float64(*x),
        VariantValue::String(s) => c.set_val_string(&EngineString::from_str(s)),
        other => {
            if let Some(x) = other.as_f64().filter(|_| !other.is_array()) {
                c.set_val_float64(x);
            }
        }
    }
    c
}

/// A VariantInterface result back as the generator's VariantValue, by `GetType()`. The generator pushes the numeric
/// types (2 to 14, and 17) as numbers and everything else as its text, so a pointer, an object or an array comes back
/// as the text the variant converts it to.
fn from_com(v: &dyn VariantInterface) -> VariantValue {
    match v.get_type() {
        0 => VariantValue::None,
        1 => VariantValue::Bool(v.get_val_bool_2()),
        6 => VariantValue::Uint32(v.get_val_uint32_2()),
        7 => VariantValue::Sint32(v.get_val_sint32_2()),
        9 => VariantValue::Sint64(v.get_val_sint64_2()),
        2..=14 | 17 => VariantValue::Float64(v.get_val_float64_2()),
        _ => {
            let mut s = EngineString::new();
            v.get_val_string(&mut s);
            VariantValue::String(s.as_str().to_owned())
        }
    }
}

impl CommandServer for GameCommandServer {
    /// Commands run through the server's execute operation, which takes the id, parameters and results.
    /// Registers this generator with the command server, presenting the generator's interface.
    fn register_command_generator(&self, generator: &Rc<CommandGenerator>) -> bool {
        let key = Rc::as_ptr(generator);
        let face = {
            let mut faces = self.faces.borrow_mut();
            if let Some((_, f)) = faces.iter().find(|(k, _)| *k == key) {
                f.clone()
            } else {
                let f: Rc<dyn CommandGeneratorInterface> = Rc::new(LuaCommandGeneratorFace(generator.clone()));
                faces.push((key, f.clone()));
                f
            }
        };
        self.server.register_command_generator(Some(face))
    }

    /// Unregisters this generator from the command server.
    fn unregister_command_generator(&self, generator: &Rc<CommandGenerator>) -> bool {
        let key = Rc::as_ptr(generator);
        let face = {
            let mut faces = self.faces.borrow_mut();
            let i = faces.iter().position(|(k, _)| *k == key);
            i.map(|i| faces.remove(i).1)
        };
        match face {
            Some(f) => self.server.unregister_command_generator(Some(f)),
            // Never registered: the set's erase finds nothing (the original still returns 1).
            None => true,
        }
    }

    fn execute_command(&self, cmd_id: u32, params: &ParameterSet, results: &mut ParameterSet) -> i32 {
        let p = av_lib::command::CommandParameterSet::new();
        let mut id = params.first_id();
        while id != -1 {
            if let Some(v) = params.get(id.cast_unsigned()) {
                p.set_parameter(id.cast_unsigned(), &*to_com(v));
            }
            id = params.next_id(id.cast_unsigned());
        }
        let r = av_lib::command::CommandParameterSet::new();
        let pi: Rc<dyn CommandParameterSetInterface> = p;
        let ri: Rc<dyn CommandParameterSetInterface> = r.clone();
        let status = self.server.execute_command_params(cmd_id, Some(pi), Some(ri));
        let mut id = r.get_first_parameter_id();
        while id != u32::MAX {
            if let Some(v) = r.get_parameter(id) {
                results.set(id, from_com(&*v));
            }
            id = r.get_next_parameter_id(id);
        }
        status
    }
}

#[cfg(test)]
mod tests;
