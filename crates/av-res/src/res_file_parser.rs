//! Module-level initialisation: header constants (colours, axes, and parser strings, which are kept once in [`crate::res_command_parser_support`]) and the three string tokens defined below are set up here.

pub use crate::res_command_parser_support::{
    K_CLOSE_BRACKETS, K_COMMENT, K_OPEN_BRACKETS, K_QUOTES, K_SWITCH_CHARS, K_UNPROCESSED_SWITCH_CHARS,
    K_VARIABLE_START, K_WHITE_SPACE,
};

/// Token for the `include` directive.
pub const K_INCLUDE_FILE_TOKEN: &str = "include";
/// Token for the `sinclude` directive.
pub const K_SILENT_INCLUDE_FILE_TOKEN: &str = "sinclude";
/// Path separator characters: backslash and forward slash.
pub const K_SEPARATORS: &str = "\\/";

/// The string constants above are `const` here, so there is nothing to initialise at startup. This empty function is kept so existing callers still resolve.
pub fn global_init() {}
