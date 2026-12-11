//! Automata COM director, registered as a child of the main COM director. This function builds the director and calls `add(fw, director)` to register it, then calls `OnStart`.

use av_automata::automata_com_director::AutomataCOMDirector;
use av_base::Framework;
use framework::class_registry::COMDllDirector;

pub type Add = fn(&Framework, COMDllDirector);

/// Creates the director as a function-local static, registers it with the root COM director, and calls `OnStart` on it.
/// The director does not override `OnStart`. The inherited base implementation only returns true, so nothing further happens at startup.
/// The root keeps the base director's class registrations (the 30 `AddCls` entries), as with the other directors in this port.
/// Automaton creation reaches these classes through `ctx().create`.
pub fn automata(fw: &Framework, add: Add) -> bool {
    let mut d = AutomataCOMDirector::new();
    add(fw, std::mem::take(&mut d.base));
    true
}
