use crate::collections::HashMap;
use crate::variant::VariantValue;

/// Ordered parameter set for commands.
/// A list of variants supporting get, set, append and remove.
#[derive(Debug, Clone, Default)]
pub struct CommandParameterSet {
    params: Vec<VariantValue>,
}

impl CommandParameterSet {
    pub fn new() -> Self {
        Self { params: Vec::new() }
    }

    pub fn count(&self) -> usize {
        self.params.len()
    }

    pub fn get(&self, index: usize) -> Option<&VariantValue> {
        self.params.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut VariantValue> {
        self.params.get_mut(index)
    }

    pub fn set(&mut self, index: usize, value: VariantValue) -> bool {
        if index < self.params.len() {
            self.params[index] = value;
            true
        } else {
            false
        }
    }

    pub fn append(&mut self, value: VariantValue) {
        self.params.push(value);
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.params.len() {
            self.params.remove(index);
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.params.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }
}

/// Trait for command handlers matching StringCommandHandler.
pub trait CommandHandler: Send + Sync {
    fn handle_command(&self, name: &str, params: &CommandParameterSet) -> bool;
}

/// Boxed closure form of a command handler.
type BoxedHandler = Box<dyn Fn(&str, &CommandParameterSet) -> bool + Send + Sync>;

/// Command handler implemented as a closure.
struct FnCommandHandler {
    handler: BoxedHandler,
}

impl CommandHandler for FnCommandHandler {
    fn handle_command(&self, name: &str, params: &CommandParameterSet) -> bool {
        (self.handler)(name, params)
    }
}

/// Command registration entry.
struct CommandEntry {
    handler: Box<dyn CommandHandler>,
}

/// Central command dispatch.
/// Routes named commands to registered handlers.
pub struct CommandServerImpl {
    commands: HashMap<String, CommandEntry>,
}

impl CommandServerImpl {
    pub fn new() -> Self {
        Self { commands: HashMap::default() }
    }

    /// Register a command handler for a name.
    pub fn register_command<H: CommandHandler + 'static>(&mut self, name: &str, handler: H) -> bool {
        let lower = name.to_ascii_lowercase();
        if self.commands.contains_key(&lower) {
            return false;
        }
        self.commands.insert(lower, CommandEntry { handler: Box::new(handler) });
        true
    }

    /// Register a command with a closure handler.
    pub fn register_command_fn<F>(&mut self, name: &str, handler: F) -> bool
    where
        F: Fn(&str, &CommandParameterSet) -> bool + Send + Sync + 'static,
    {
        let h = FnCommandHandler { handler: Box::new(handler) };
        self.register_command(name, h)
    }

    /// Unregister a command.
    pub fn unregister_command(&mut self, name: &str) -> bool {
        self.commands.remove(&name.to_ascii_lowercase()).is_some()
    }

    /// Send a command to its handler.
    pub fn send_command(&self, name: &str, params: &CommandParameterSet) -> bool {
        let lower = name.to_ascii_lowercase();
        if let Some(entry) = self.commands.get(&lower) { entry.handler.handle_command(name, params) } else { false }
    }

    pub fn has_command(&self, name: &str) -> bool {
        self.commands.contains_key(&name.to_ascii_lowercase())
    }

    pub fn command_count(&self) -> usize {
        self.commands.len()
    }
}

impl Default for CommandServerImpl {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
