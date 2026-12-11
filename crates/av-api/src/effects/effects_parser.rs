//! EffectsParserInterface: written by hand by the R0 sheet (tools/sc4skel.py --rust-iface could not cut it).
//! Conventions: docs/reference/av-iface.md.

use crate::*;
use std::ffi::c_void;
use std::rc::Rc;

/// IID of the effects parser interface (`IID_ISC4_EFFECTS_PARSER`).
pub const IID_EFFECTS_PARSER: u32 = 0x6956babc;

/// Secondary vtable for the effects parser, a subobject of the parser.
/// There is no standalone type info for the interface or for the command parser interface, so the command parser interface's 16 slots are flattened here: 0..2 are `Object`, 3..15 the command parser's, 16..18 the effects parser's.
/// Slot targets below are those of the primary vtable; the secondary entries are thunks.
#[av_derive::fakeable]
pub trait EffectsParserInterface: Object {
    // The interface lookup (Object).
    // `AddRef` (Object).
    // `Release` (Object).
    // `init`, which tail-calls the primary vtable's `RegisterCommands`; returns nothing.
    fn init(&self);
    /// The command parser's `shutdown`.
    fn shutdown(&self);
    /// The effects parser's `parse_begin`.
    fn parse_begin(&self);
    /// The effects parser's `parse_end_success`.
    fn parse_end_success(&self);
    /// The effects parser's `parse_end`.
    fn parse_end(&self);
    /// The command parser's `parse_command`, taking a string.
    fn parse_command(&self, line: &str);
    /// The command parser's `set_variable`, taking a name and a value string.
    fn set_variable(&self, name: &str, string: &str);
    /// The command parser's `push_namespace`, taking a name.
    fn push_namespace(&self, name: &str);
    /// The command parser's `pop_namespace`.
    fn pop_namespace(&self);
    /// The command parser's `purge_namespace`, taking a name.
    fn purge_namespace(&self, name: &str);
    /// Returns `this`, the parser itself.
    fn state(&self) -> *mut c_void;
    /// `ready_to_parse` returns `manager != null`, i.e. true when a manager is set.
    fn ready_to_parse(&self) -> bool;
    /// The command parser's `variable`; returns the variable's value from the variable map, or null when it is undefined.
    fn variable(&self, name: &str) -> Option<String>;
    /// (the secondary entry is a thunk to this): sets the manager.
    /// Takes a new reference on the new manager and releases the old one, queries the manager for the effects collection interface, and clears the resource-saving flag.
    fn set_manager(&self, manager: Option<&Rc<dyn EffectsManagerInterface>>);
    /// Enables resource saving.
    fn enable_resource_saving(&self);
    /// Starts test effects.
    fn start_test_effects(&self);
}
framework::interface_id!(dyn EffectsParserInterface = IID_EFFECTS_PARSER);
